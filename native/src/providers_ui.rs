use crate::{
    Launcher, UninstallTarget,
    header::{button_tooltip, pill},
    icons::icon,
    library::FerestreSetup,
    views::{modal, switch_pill, text_button},
};
use gpui::{prelude::*, *};
use gpui_ce_elements::editable_text::{EditableTextState, text_input};
use raesir_backend::{
    providers::ProviderId,
    retroachievements::emulators::{EmulatorSyncStatus, SyncState},
};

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
        self.refresh_detected_emulators(cx);
        cx.notify();
    }

    pub(crate) fn refresh_detected_emulators(&mut self, cx: &mut Context<Self>) {
        if self.emulators_detecting {
            return;
        }
        self.emulators_detecting = true;
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let (detected, setups) = cx
                .background_executor()
                .spawn(async move { (backend.detect_emulators(), backend.inspect_emulator_setups()) })
                .await;
            this.update(cx, |this, cx| {
                this.detected_emulators = detected.clone();
                this.emulator_setups = setups;
                this.emulators_detecting = false;
                if let Some(modal) = &mut this.sideload_modal {
                    modal.detected = detected;
                    modal.detecting = false;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn install_emulator_provider(&mut self, def_id: String, cx: &mut Context<Self>) {
        if self.closing || self.emulator_task.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let id_for_task = def_id.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let installed = backend.install_emulator(&id_for_task)?;
                    let detected = backend.detect_emulators();
                    let setups = backend.inspect_emulator_setups();
                    Ok::<_, String>((installed, detected, setups))
                })
                .await;
            this.update(cx, |this, cx| {
                this.emulator_task = None;
                match result {
                    Ok((installed, detected, setups)) => {
                        this.detected_emulators = detected.clone();
                        this.emulator_setups = setups;
                        let installed_id = installed.definition_id.clone();
                        let installed_name = installed.name.clone();
                        if let Some(modal) = &mut this.sideload_modal {
                            modal.detected = detected;
                            if modal.selected_emulator == installed_id {
                                this.select_emulator_in_modal(&installed_id, cx);
                            }
                        }
                        this.notice(format!("{installed_name} installed & configured."), cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        });
        self.emulator_task = Some((def_id, ProviderAction::Install, task));
        cx.notify();
    }

    pub(crate) fn uninstall_emulator_provider(&mut self, def_id: String, cx: &mut Context<Self>) {
        if self.closing || self.emulator_task.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let id_for_task = def_id.clone();
        let label = raesir_backend::emulation::definition(&def_id)
            .map_or(def_id.clone(), |d| d.name.to_owned());
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend.uninstall_emulator(&id_for_task)?;
                    Ok::<_, String>((backend.detect_emulators(), backend.inspect_emulator_setups()))
                })
                .await;
            this.update(cx, |this, cx| {
                this.emulator_task = None;
                match result {
                    Ok((detected, setups)) => {
                        this.detected_emulators = detected.clone();
                        this.emulator_setups = setups;
                        if let Some(modal) = &mut this.sideload_modal {
                            modal.detected = detected;
                        }
                        this.notice(format!("{label} uninstalled."), cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        });
        self.emulator_task = Some((def_id, ProviderAction::Uninstall, task));
        cx.notify();
    }

    pub(crate) fn pick_switch_keys(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Select prod.keys / title.keys (or .zip)".into()),
        });
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(selected))) = paths.await else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    let report = backend.install_switch_keys(&selected)?;
                    let setups = backend.inspect_emulator_setups();
                    Ok::<_, String>((report, setups))
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((report, setups)) => {
                        this.emulator_setups = setups;
                        this.notice(
                            format!("Installed Switch keys: {}", report.files_installed.join(", ")),
                            cx,
                        );
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn pick_switch_firmware(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some("Select Switch Firmware (.zip or folder)".into()),
        });
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(selected))) = paths.await else {
                return;
            };
            let Some(first) = selected.into_iter().next() else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    let count = backend.install_switch_firmware(&first)?;
                    let setups = backend.inspect_emulator_setups();
                    Ok::<_, String>((count, setups))
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((count, setups)) => {
                        this.emulator_setups = setups;
                        this.notice(format!("Installed {count} Switch firmware files."), cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn pick_emulated_games(&mut self, def_id: String, cx: &mut Context<Self>) {
        let name = raesir_backend::emulation::definition(&def_id)
            .map_or(def_id.as_str(), |d| d.name);
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some(format!("Add {name} game files or folders").into()),
        });
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(selected))) = paths.await else {
                return;
            };
            let result = cx
                .background_executor()
                .spawn(async move {
                    let (imported, report, steam_sync) =
                        backend.import_emulated_games(&def_id, &selected)?;
                    let setups = backend.inspect_emulator_setups();
                    Ok::<_, String>((imported, report, steam_sync, setups))
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((imported, report, steam_sync, setups)) => {
                        this.emulator_setups = setups;
                        this.apply_report(report, cx);
                        let mut parts = Vec::new();
                        if imported.roms_added > 0 {
                            parts.push(format!("{} game(s) added", imported.roms_added));
                        }
                        if imported.wiiu_content_installed > 0 {
                            parts.push(format!(
                                "{} Wii U update/DLC installed",
                                imported.wiiu_content_installed
                            ));
                        }
                        if let Some(sync) = steam_sync
                            && (sync.shortcuts_added > 0 || sync.covers_written > 0)
                        {
                            parts.push(format!(
                                "synced to Steam ({} shortcuts, {} covers)",
                                sync.shortcuts_added + sync.shortcuts_updated,
                                sync.covers_written
                            ));
                        }
                        if parts.is_empty() {
                            parts.push("Emulator library refreshed".into());
                        }
                        this.notice(parts.join(" · "), cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn configure_emulator_now(
        &mut self,
        def_id: String,
        deck_mode: bool,
        cx: &mut Context<Self>,
    ) {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let applied = backend.configure_emulator(&def_id, deck_mode, true)?;
                    let setups = backend.inspect_emulator_setups();
                    Ok::<_, String>((applied, setups))
                })
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok((applied, setups)) => {
                        this.emulator_setups = setups;
                        let msg = if applied.is_empty() {
                            "Emulator configuration updated.".into()
                        } else {
                            applied.join(" · ")
                        };
                        this.notice(msg, cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn sync_emulated_to_steam_now(&mut self, cx: &mut Context<Self>) {
        if self.emulator_steam_syncing {
            return;
        }
        self.emulator_steam_syncing = true;
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.sync_emulated_to_steam() })
                .await;
            this.update(cx, |this, cx| {
                this.emulator_steam_syncing = false;
                match result {
                    Ok(sync) => {
                        this.notice(
                            format!(
                                "Steam synced: {} added, {} updated, {} cover assets. Restart Steam to see new tiles.",
                                sync.shortcuts_added, sync.shortcuts_updated, sync.covers_written
                            ),
                            cx,
                        );
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn close_providers(&mut self, cx: &mut Context<Self>) {
        self.providers_open = false;
        self.gog_sign_in_open = false;
        self.retro_sign_in_open = false;
        self.gog_code_input.update(cx, |s, cx| s.emplace("", cx));
        self.retro_pass_input.update(cx, |s, cx| s.emplace("", cx));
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
            ProviderId::Gog => {
                let backend = self.backend.clone();
                let task = cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { backend.install_gog() })
                        .await;
                    this.update(cx, |this, cx| {
                        this.provider_task = None;
                        match result {
                            Ok(report) => {
                                this.apply_report(report, cx);
                                this.refresh_store_search_if_active(cx);
                                this.notice("GOG tools (gogdl & Comet) installed.".into(), cx);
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
            ProviderId::Gog => {
                let backend = self.backend.clone();
                let task = cx.spawn(async move |this, cx| {
                    let result = cx
                        .background_executor()
                        .spawn(async move { backend.uninstall_gog() })
                        .await;
                    this.update(cx, |this, cx| {
                        this.provider_task = None;
                        match result {
                            Ok(report) => {
                                this.apply_report(report, cx);
                                this.refresh_store_search_if_active(cx);
                                this.notice("GOG tools uninstalled.".into(), cx);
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

    pub(crate) fn open_gog_login(&mut self, cx: &mut Context<Self>) {
        self.gog_sign_in_open = true;
        let url = raesir_backend::gog::LOGIN_URL.to_owned();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    raesir_backend::actions::dispatch(&raesir_backend::model::ActionTarget::Url {
                        url,
                    })
                })
                .await;
            if let Err(error) = result {
                this.update(cx, |this, cx| this.notice(error, cx)).ok();
            }
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn submit_gog_sign_in(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.provider_task.is_some() {
            return;
        }
        let code = self.gog_code_input.read(cx).as_str().trim().to_owned();
        if code.is_empty() {
            self.notice("Paste the GOG auth code or redirect URL first.".into(), cx);
            return;
        }
        self.gog_code_input.update(cx, |s, cx| s.emplace("", cx));
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.sign_in_gog(&code) })
                .await;
            this.update(cx, |this, cx| {
                this.provider_task = None;
                match result {
                    Ok((account, report)) => {
                        this.gog_sign_in_open = false;
                        this.apply_report(report, cx);
                        this.refresh_store_search_if_active(cx);
                        let name = if account.username.is_empty() {
                            "GOG".into()
                        } else {
                            format!("GOG as {}", account.username)
                        };
                        this.notice(format!("Signed in to {name}."), cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        });
        self.provider_task = Some((ProviderId::Gog, ProviderAction::SignIn, task));
        cx.notify();
    }

    pub(crate) fn sign_out_gog(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.provider_task.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.sign_out_gog() })
                .await;
            this.update(cx, |this, cx| {
                this.provider_task = None;
                match result {
                    Ok(report) => {
                        this.gog_sign_in_open = false;
                        this.apply_report(report, cx);
                        this.refresh_store_search_if_active(cx);
                        this.notice("Signed out of GOG.".into(), cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        });
        self.provider_task = Some((ProviderId::Gog, ProviderAction::SignOut, task));
        cx.notify();
    }

    pub(crate) fn submit_retro_sign_in(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.retro_task.is_some() {
            return;
        }
        let username = self.retro_user_input.read(cx).as_str().trim().to_owned();
        let password = self.retro_pass_input.read(cx).as_str().to_owned();
        let api_key = self.retro_key_input.read(cx).as_str().trim().to_owned();
        let hardcore = self.retro_hardcore_draft;
        let sync_emulators = self.retro_sync_draft;
        self.retro_pass_input.update(cx, |s, cx| s.emplace("", cx));
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    backend.sign_in_retro(&username, &password, &api_key, hardcore, sync_emulators)
                })
                .await;
            this.update(cx, |this, cx| {
                this.retro_task = None;
                match result {
                    Ok((account, sync)) => {
                        this.retro_sign_in_open = false;
                        this.retro_user_input.update(cx, |s, cx| s.emplace("", cx));
                        this.retro_key_input.update(cx, |s, cx| s.emplace("", cx));
                        let summary = format_emulator_sync(&sync);
                        let msg = if summary.is_empty() {
                            format!("Signed in to RetroAchievements as {}.", account.username)
                        } else {
                            format!(
                                "Signed in to RetroAchievements as {}. {summary}",
                                account.username
                            )
                        };
                        this.notice(msg, cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        });
        self.retro_task = Some(task);
        cx.notify();
    }

    pub(crate) fn sign_out_retro(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.retro_task.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.sign_out_retro() })
                .await;
            this.update(cx, |this, cx| {
                this.retro_task = None;
                match result {
                    Ok(sync) => {
                        let summary = format_emulator_sync(&sync);
                        let msg = if summary.is_empty() {
                            "Signed out of RetroAchievements.".into()
                        } else {
                            format!("Signed out of RetroAchievements. {summary}")
                        };
                        this.notice(msg, cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        });
        self.retro_task = Some(task);
        cx.notify();
    }

    pub(crate) fn toggle_retro_hardcore(&mut self, hardcore: bool, cx: &mut Context<Self>) {
        if self.closing || self.retro_task.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.set_retro_hardcore(hardcore) })
                .await;
            this.update(cx, |this, cx| {
                this.retro_task = None;
                match result {
                    Ok((account, sync)) => {
                        let mode = if account.hardcore {
                            "Hardcore"
                        } else {
                            "Softcore"
                        };
                        let summary = format_emulator_sync(&sync);
                        let msg = if summary.is_empty() {
                            format!("RetroAchievements set to {mode} mode.")
                        } else {
                            format!("RetroAchievements set to {mode} mode. {summary}")
                        };
                        this.notice(msg, cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        });
        self.retro_task = Some(task);
        cx.notify();
    }

    pub(crate) fn sync_retro_emulators(&mut self, cx: &mut Context<Self>) {
        if self.closing || self.retro_task.is_some() {
            return;
        }
        let backend = self.backend.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { backend.sync_retro_emulators() })
                .await;
            this.update(cx, |this, cx| {
                this.retro_task = None;
                match result {
                    Ok(sync) => {
                        let summary = format_emulator_sync(&sync);
                        let msg = if summary.is_empty() {
                            "No supported emulators were found to sync.".into()
                        } else {
                            summary
                        };
                        this.notice(msg, cx);
                    }
                    Err(error) => this.notice(error, cx),
                }
                cx.notify();
            })
            .ok();
        });
        self.retro_task = Some(task);
        cx.notify();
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
                                    this.close_providers(cx);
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
                                || (matches!(id, ProviderId::EpicV2 | ProviderId::Gog)
                                    && active_task.is_some());
                            let local_collection = id.is_local_collection();
                            let state_label = match (local_collection, status.detected, status.managed_installed) {
                                (true, true, _) => "Active",
                                (true, false, _) => "No games added",
                                (false, true, true) => "Installed via Raesir",
                                (false, true, false) => "Detected",
                                (false, false, _) => "Not detected",
                            };
                            let can_sign_in = status.detected
                                && matches!(
                                    id,
                                    ProviderId::EpicV2 | ProviderId::Gog | ProviderId::Xbox
                                );
                            let gog_user = (id == ProviderId::Gog && status.signed_in == Some(true))
                                .then(|| self.backend.gog_account())
                                .flatten()
                                .map(|a| a.username)
                                .filter(|u| !u.is_empty());
                            let path_detected =
                                status.detected_path.is_some() || status.custom_path.is_some();
                            let path_text = status
                                .detected_path
                                .clone()
                                .or_else(|| status.custom_path.clone())
                                .unwrap_or_else(|| {
                                    if local_collection {
                                        "Add games or ROM folders using the + button".into()
                                    } else {
                                        "No path detected".into()
                                    }
                                });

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
                                                        .px(rems(0.55))
                                                        .py(rems(0.15))
                                                        .rounded_full()
                                                        .bg(if status.detected {
                                                            rgba(0xffffff22)
                                                        } else {
                                                            rgba(0xffffff12)
                                                        })
                                                        .text_color(if status.detected {
                                                            rgb(0xf0f8f3)
                                                        } else {
                                                            rgb(0xb4c0ba)
                                                        })
                                                        .child(state_label),
                                                )
                                                .when_some(gog_user, |d, user| {
                                                    d.child(
                                                        div()
                                                            .px(rems(0.55))
                                                            .py(rems(0.15))
                                                            .rounded_full()
                                                            .bg(rgba(0xffffff16))
                                                            .text_color(rgb(0xd7e3dd))
                                                            .child(user),
                                                    )
                                                }),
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
                                                .text_color(rgb(0xb4c0ba))
                                                .child(path_text),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_none()
                                                .items_center()
                                                .gap(rems(0.35))
                                                .when(!local_collection, |d| {
                                                    d.child(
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
                                                })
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
                                                                rgba(0xffffff24)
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
                                                                        (ProviderId::Gog, true) => {
                                                                            this.sign_out_gog(cx);
                                                                        }
                                                                        (
                                                                            ProviderId::Gog,
                                                                            false,
                                                                        ) => {
                                                                            this.open_gog_login(cx);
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
                                                .when(!local_collection && !status.detected, |d| {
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
                                                        .bg(rgba(0xffffff24))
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
                                        id == ProviderId::Gog
                                            && self.gog_sign_in_open
                                            && status.signed_in != Some(true),
                                        |d| {
                                            d.child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .gap(rems(0.45))
                                                    .pt(rems(0.2))
                                                    .child(inline_input(
                                                        "gog-auth-code",
                                                        &self.gog_code_input,
                                                        "Paste GOG auth code or redirect URL",
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_end()
                                                            .gap(rems(0.35))
                                                            .child(
                                                                text_button(
                                                                    "gog-open-login",
                                                                    "Open login page",
                                                                )
                                                                .bg(rgba(0xffffff12))
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.open_gog_login(cx);
                                                                    },
                                                                )),
                                                            )
                                                            .child(
                                                                text_button(
                                                                    "gog-cancel-sign-in",
                                                                    "Cancel",
                                                                )
                                                                .bg(rgba(0xffffff12))
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        this.gog_sign_in_open = false;
                                                                        this.gog_code_input.update(
                                                                            cx,
                                                                            |s, cx| s.emplace("", cx),
                                                                        );
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                            )
                                                            .child(
                                                                text_button(
                                                                    "gog-submit-sign-in",
                                                                    if busy {
                                                                        "Signing in…"
                                                                    } else {
                                                                        "Connect"
                                                                    },
                                                                )
                                                                .bg(rgba(0xffffff24))
                                                                .when(!busy, |d| {
                                                                    d.on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.submit_gog_sign_in(
                                                                                cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                }),
                                                            ),
                                                    ),
                                            )
                                        },
                                    )
                                    .when(
                                        id == ProviderId::Emulated,
                                        |d| d.child(self.emulated_downloads_section(cx)),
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
                            }))
                            .child(self.retro_provider_row(cx)),
                        ),
                )
        })
        .into_any_element()
    }

    fn retro_provider_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let account = self.backend.retro_account();
        let busy = self.retro_task.is_some();
        let signed_in = account.is_some();
        let badge_label = match &account {
            Some(a) => format!("Signed in as {}", a.username),
            None => "Not signed in".into(),
        };
        let subtitle = match &account {
            Some(a) => {
                let mode = if a.hardcore {
                    "Hardcore mode"
                } else {
                    "Softcore mode"
                };
                let api = if a.api_key.is_empty() {
                    "Token auth"
                } else {
                    "Web API key set"
                };
                format!("{mode} · {api}")
            }
            None => "ROM achievements & emulator config sync".into(),
        };
        let points_badge = account
            .as_ref()
            .filter(|a| a.points > 0)
            .map(|a| format!("{} pts", a.points));
        let has_token = account.as_ref().is_some_and(|a| !a.token.is_empty());
        let hardcore_enabled = account.as_ref().is_some_and(|a| a.hardcore);

        div()
            .flex_none()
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
                            .child(icon("star").size(rems(1.45)).text_color(rgb(0xf3ce68)))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("RetroAchievements"),
                            )
                            .child(
                                div()
                                    .px(rems(0.55))
                                    .py(rems(0.15))
                                    .rounded_full()
                                    .bg(if signed_in {
                                        rgba(0xffffff22)
                                    } else {
                                        rgba(0xffffff12)
                                    })
                                    .text_color(if signed_in {
                                        rgb(0xf0f8f3)
                                    } else {
                                        rgb(0xb4c0ba)
                                    })
                                    .child(badge_label),
                            )
                            .when_some(points_badge, |d, pts| {
                                d.child(
                                    div()
                                        .px(rems(0.55))
                                        .py(rems(0.15))
                                        .rounded_full()
                                        .bg(rgba(0xf3ce6822))
                                        .text_color(rgb(0xf3ce68))
                                        .child(pts),
                                )
                            }),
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
                            .text_color(rgb(0xb4c0ba))
                            .child(subtitle),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(rems(0.35))
                            .when(signed_in, |d| {
                                d.child(
                                    div()
                                        .id("retro-hardcore-toggle")
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.35))
                                        .cursor_pointer()
                                        .child(
                                            div()
                                                .text_color(rgb(0xc8d2cd))
                                                .child("Hardcore"),
                                        )
                                        .child(switch_pill(hardcore_enabled))
                                        .when(!busy, |d| {
                                            d.on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_retro_hardcore(!hardcore_enabled, cx);
                                            }))
                                        }),
                                )
                                .when(has_token, |d| {
                                    d.child(
                                        text_button(
                                            "retro-sync-emulators",
                                            if busy { "Working…" } else { "Sync emulators" },
                                        )
                                        .bg(rgba(0xffffff12))
                                        .when(!busy, |d| {
                                            d.on_click(cx.listener(|this, _, _, cx| {
                                                this.sync_retro_emulators(cx);
                                            }))
                                        }),
                                    )
                                })
                                .child(
                                    text_button(
                                        "retro-sign-out",
                                        if busy { "Working…" } else { "Sign out" },
                                    )
                                    .bg(rgba(0xff8f8f22))
                                    .when(!busy, |d| {
                                        d.on_click(cx.listener(|this, _, _, cx| {
                                            this.sign_out_retro(cx);
                                        }))
                                    }),
                                )
                            })
                            .when(!signed_in, |d| {
                                d.child(
                                    text_button(
                                        "retro-sign-in-open",
                                        if self.retro_sign_in_open {
                                            "Hide"
                                        } else {
                                            "Sign in"
                                        },
                                    )
                                    .bg(rgba(0xffffff24))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.retro_sign_in_open = !this.retro_sign_in_open;
                                        if !this.retro_sign_in_open {
                                            this.retro_pass_input
                                                .update(cx, |s, cx| s.emplace("", cx));
                                        }
                                        cx.notify();
                                    })),
                                )
                            }),
                    ),
            )
            .when(!signed_in && self.retro_sign_in_open, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(rems(0.45))
                        .pt(rems(0.2))
                        .child(inline_input(
                            "retro-username",
                            &self.retro_user_input,
                            "RetroAchievements username",
                        ))
                        .child(inline_input(
                            "retro-password",
                            &self.retro_pass_input,
                            "Password (exchanged for token, never stored)",
                        ))
                        .child(inline_input(
                            "retro-api-key",
                            &self.retro_key_input,
                            "Optional Web API key (for unlock timestamps)",
                        ))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(rems(0.5))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.75))
                                        .child(
                                            div()
                                                .id("retro-draft-hardcore")
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.35))
                                                .cursor_pointer()
                                                .child(
                                                    div()
                                                        .text_color(rgb(0xc8d2cd))
                                                        .child("Hardcore"),
                                                )
                                                .child(switch_pill(self.retro_hardcore_draft))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.retro_hardcore_draft =
                                                        !this.retro_hardcore_draft;
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id("retro-draft-sync")
                                                .flex()
                                                .items_center()
                                                .gap(rems(0.35))
                                                .cursor_pointer()
                                                .child(
                                                    div()
                                                        .text_color(rgb(0xc8d2cd))
                                                        .child("Sync emulators"),
                                                )
                                                .child(switch_pill(self.retro_sync_draft))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.retro_sync_draft = !this.retro_sync_draft;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(rems(0.35))
                                        .child(
                                            text_button("retro-cancel", "Cancel")
                                                .bg(rgba(0xffffff12))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.retro_sign_in_open = false;
                                                    this.retro_pass_input
                                                        .update(cx, |s, cx| s.emplace("", cx));
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            text_button(
                                                "retro-connect",
                                                if busy { "Signing in…" } else { "Connect" },
                                            )
                                            .bg(rgba(0xffffff24))
                                            .when(!busy, |d| {
                                                d.on_click(cx.listener(|this, _, _, cx| {
                                                    this.submit_retro_sign_in(cx);
                                                }))
                                            }),
                                        ),
                                ),
                        ),
                )
            })
            .into_any_element()
    }

    fn emulated_downloads_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let specs = raesir_backend::emulation::install_specs();
        if specs.is_empty() {
            return div().into_any_element();
        }
        let active = self
            .emulator_task
            .as_ref()
            .map(|(id, action, _)| (id.as_str(), *action));
        let any_busy = active.is_some();
        let any_roms = self.emulator_setups.values().any(|s| s.rom_count > 0);
        let on_deck = raesir_backend::emulation::is_steam_deck();

        let status_chip = |label: String, ok: bool| {
            div()
                .px(rems(0.5))
                .py(rems(0.15))
                .rounded_full()
                .bg(if ok {
                    rgba(0x4ade8022)
                } else {
                    rgba(0xfbbf2422)
                })
                .text_color(if ok {
                    rgb(0x9ff4bc)
                } else {
                    rgb(0xf6d48b)
                })
                .child(label)
        };

        let installed_specs: Vec<_> = specs
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                self.detected_emulators
                    .iter()
                    .any(|d| d.definition_id == s.id)
            })
            .collect();
        let available_specs: Vec<_> = specs
            .iter()
            .enumerate()
            .filter(|(_, s)| {
                !self
                    .detected_emulators
                    .iter()
                    .any(|d| d.definition_id == s.id)
            })
            .collect();
        let show_available = self.emulators_catalog_open || installed_specs.is_empty();

        let render_spec = |idx: usize, spec: &raesir_backend::emulation::EmulatorInstallSpec, cx: &mut Context<Self>| {
                let detected = self
                    .detected_emulators
                    .iter()
                    .find(|d| d.definition_id == spec.id);
                let setup = self.emulator_setups.get(spec.id);
                let row_action = active.and_then(|(id, act)| (id == spec.id).then_some(act));
                let installed = detected.is_some();
                let uninstallable = detected
                    .is_some_and(|d| matches!(d.source.as_str(), "Raesir" | "Flatpak"));
                let status_text = match detected {
                    Some(d) => format!("{} · {}", spec.console_label, d.source),
                    None => spec.console_label.to_owned(),
                };
                let is_switch = matches!(spec.id, "eden" | "ryubing" | "kenji_nx");
                let is_cemu = spec.id == "cemu";
                let id_install = spec.id.to_owned();
                let id_uninstall = spec.id.to_owned();
                let id_add_games = spec.id.to_owned();
                let id_config = spec.id.to_owned();
                let rom_count = setup.map_or(0, |s| s.rom_count);
                let keys_ok = setup.and_then(|s| s.keys_installed);
                let fw_ok = setup.and_then(|s| s.firmware_installed);
                let audio_ok = setup.and_then(|s| s.audio_ready);
                let ctrl_ok = setup.and_then(|s| s.controller_ready);

                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.4))
                    .px(rems(0.65))
                    .py(rems(0.5))
                    .rounded(rems(0.65))
                    .bg(rgba(0xffffff0a))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(rems(0.6))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.5))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(spec.name),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(rgb(0xb4c0ba))
                                            .child(status_text),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .items_center()
                                    .gap(rems(0.35))
                                    .when(!installed, |d| {
                                        let label = if row_action == Some(ProviderAction::Install) {
                                            ProviderAction::Install.label()
                                        } else {
                                            "Install"
                                        };
                                        d.child(
                                            text_button(("emu-provider-install", idx), label)
                                                .bg(rgba(0xffffff22))
                                                .when(!any_busy, |b| {
                                                    b.on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.install_emulator_provider(
                                                                id_install.clone(),
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                }),
                                        )
                                    })
                                    .when(installed, |d| {
                                        d.child(
                                            text_button(("emu-add-games", idx), "Add games")
                                                .bg(rgba(0xffffff1a))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.pick_emulated_games(
                                                        id_add_games.clone(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                    })
                                    .when(installed && uninstallable, |d| {
                                        let label = if row_action == Some(ProviderAction::Uninstall)
                                        {
                                            ProviderAction::Uninstall.label()
                                        } else {
                                            "Uninstall"
                                        };
                                        d.child(
                                            text_button(("emu-provider-uninstall", idx), label)
                                                .bg(rgba(0xff6b6b33))
                                                .text_color(rgb(0xffb4b4))
                                                .when(!any_busy, |b| {
                                                    b.on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.uninstall_emulator_provider(
                                                                id_uninstall.clone(),
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                }),
                                        )
                                    }),
                            ),
                    )
                    .when(installed && (is_switch || is_cemu || rom_count > 0), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(rems(0.45))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(rems(0.35))
                                        .when_some(keys_ok, |c, ok| {
                                            c.child(status_chip(
                                                if ok {
                                                    "Keys ✓".into()
                                                } else {
                                                    "Keys needed".into()
                                                },
                                                ok,
                                            ))
                                        })
                                        .when_some(fw_ok, |c, ok| {
                                            c.child(status_chip(
                                                if ok {
                                                    "Firmware ✓".into()
                                                } else {
                                                    "No firmware".into()
                                                },
                                                ok,
                                            ))
                                        })
                                        .when_some(audio_ok, |c, ok| {
                                            c.child(status_chip(
                                                if ok {
                                                    "Audio ✓".into()
                                                } else {
                                                    "Audio needs setup".into()
                                                },
                                                ok,
                                            ))
                                        })
                                        .when_some(ctrl_ok.filter(|_| on_deck || is_cemu), |c, ok| {
                                            c.child(status_chip(
                                                if ok {
                                                    "Controller ✓".into()
                                                } else {
                                                    "Controller setup".into()
                                                },
                                                ok,
                                            ))
                                        })
                                        .when(rom_count > 0, |c| {
                                            c.child(
                                                div()
                                                    .px(rems(0.5))
                                                    .py(rems(0.15))
                                                    .rounded_full()
                                                    .bg(rgba(0xffffff14))
                                                    .text_color(rgb(0xdce6e1))
                                                    .child(format!("{rom_count} games")),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(rems(0.35))
                                        .when(is_switch, |c| {
                                            c.child(
                                                text_button(("emu-switch-keys", idx), "Keys")
                                                    .bg(rgba(0xffffff16))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.pick_switch_keys(cx);
                                                    })),
                                            )
                                            .child(
                                                text_button(("emu-switch-fw", idx), "Firmware")
                                                    .bg(rgba(0xffffff16))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.pick_switch_firmware(cx);
                                                    })),
                                            )
                                        })
                                        .when(spec.id == "eden" || is_cemu, |c| {
                                            let label = if on_deck {
                                                "Deck setup"
                                            } else if is_cemu {
                                                "Fix audio & Deck"
                                            } else {
                                                "Deck setup"
                                            };
                                            let use_deck = true;
                                            c.child(
                                                text_button(("emu-config", idx), label)
                                                    .bg(rgba(0xffffff16))
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.configure_emulator_now(
                                                                id_config.clone(),
                                                                use_deck,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            )
                                        }),
                                ),
                        )
                    })
        };

        div()
            .flex()
            .flex_col()
            .gap(rems(0.45))
            .pt(rems(0.35))
            .border_t_1()
            .border_color(rgba(0xffffff16))
            .when(any_roms, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.6))
                        .px(rems(0.65))
                        .py(rems(0.45))
                        .rounded(rems(0.65))
                        .bg(rgba(0xffffff10))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(rgb(0xdce6e1))
                                .child(if on_deck {
                                    "Steam Deck · Shortcuts & covers sync to Steam"
                                } else {
                                    "Export emulated games & covers to Steam"
                                }),
                        )
                        .child(
                            text_button(
                                "emu-sync-steam",
                                if self.emulator_steam_syncing {
                                    "Syncing…"
                                } else {
                                    "Sync to Steam"
                                },
                            )
                            .bg(rgba(0xffffff22))
                            .when(!self.emulator_steam_syncing, |b| {
                                b.on_click(cx.listener(|this, _, _, cx| {
                                    this.sync_emulated_to_steam_now(cx);
                                }))
                            }),
                        ),
                )
            })
            .children(installed_specs.into_iter().map(|(idx, spec)| render_spec(idx, spec, cx)))
            .when(!available_specs.is_empty() && !self.detected_emulators.is_empty(), |d| {
                let toggle_label = if show_available {
                    "Hide available emulators".to_owned()
                } else {
                    format!("Install more emulators ({})", available_specs.len())
                };
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .child(
                            text_button("emu-toggle-catalog", toggle_label)
                                .bg(rgba(0xffffff12))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.emulators_catalog_open = !this.emulators_catalog_open;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .when(show_available, |d| {
                d.children(
                    available_specs
                        .into_iter()
                        .map(|(idx, spec)| render_spec(idx, spec, cx)),
                )
            })
            .into_any_element()
    }
}

fn inline_input(
    id: &'static str,
    state: &Entity<EditableTextState>,
    placeholder: &'static str,
) -> Div {
    pill()
        .w_full()
        .min_h(rems(2.65))
        .flex()
        .items_center()
        .rounded(rems(0.75))
        .px(rems(0.85))
        .py(rems(0.45))
        .bg(rgba(0x121212b3))
        .child(
            text_input(id)
                .state(state.downgrade())
                .placeholder(placeholder)
                .placeholder_color(rgb(0x8e9d96))
                .flex_1()
                .min_w_0()
                .whitespace_nowrap()
                .overflow_x_scroll()
                .line_height(rems(1.5))
                .caret_color(rgb_to_hsla(rgb(0xf0f8f3)))
                .selection_color(rgb_to_hsla(rgba(0xffffff40)))
                .caret_blink_interval_500ms(),
        )
}

fn format_emulator_sync(results: &[EmulatorSyncStatus]) -> String {
    let mut synced = Vec::new();
    let mut cleared = Vec::new();
    let mut skipped_running = Vec::new();
    let mut failed = Vec::new();
    for entry in results {
        match &entry.state {
            SyncState::SignedIn => synced.push(entry.emulator.name()),
            SyncState::SignedOut => cleared.push(entry.emulator.name()),
            SyncState::Running => skipped_running.push(entry.emulator.name()),
            SyncState::Failed(err) => {
                failed.push(format!("{} ({err})", entry.emulator.name()));
            }
            SyncState::NotSetUp => {}
        }
    }
    let mut parts = Vec::new();
    if !synced.is_empty() {
        parts.push(format!("Synced {}", synced.join(", ")));
    }
    if !cleared.is_empty() {
        parts.push(format!("Cleared {}", cleared.join(", ")));
    }
    if !skipped_running.is_empty() {
        parts.push(format!("Skipped running: {}", skipped_running.join(", ")));
    }
    if !failed.is_empty() {
        parts.push(format!("Failed: {}", failed.join(", ")));
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::format_emulator_sync;
    use raesir_backend::retroachievements::emulators::{
        Emulator, EmulatorSyncStatus, SyncState,
    };

    #[test]
    fn formats_emulator_sync_summary_concisely() {
        let summary = format_emulator_sync(&[
            EmulatorSyncStatus {
                emulator: Emulator::RetroArch,
                config: None,
                state: SyncState::SignedIn,
            },
            EmulatorSyncStatus {
                emulator: Emulator::Dolphin,
                config: None,
                state: SyncState::Running,
            },
            EmulatorSyncStatus {
                emulator: Emulator::Pcsx2,
                config: None,
                state: SyncState::NotSetUp,
            },
        ]);
        assert_eq!(summary, "Synced RetroArch · Skipped running: Dolphin");
    }
}
