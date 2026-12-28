use crate::{
    Launcher,
    console::{feedback::UiSound, glyphs::glyph_badge},
    gamepad::{GlyphFamily, HapticCue, Pad},
    header::{BAR_HEIGHT, pill},
    icons::icon,
    theme,
};
use gpui::{prelude::*, *};
use raesir_backend::overlay::system::{NetworkStatus, PowerAction, SystemStatus, run_power_action};

pub const CONSOLE_TABS: [(u8, &str, &str); 5] = [
    (0, "all", "All"),
    (1, "library-symbolic", "Owned"),
    (2, "play-symbolic", "Available"),
    (3, "shopping-cart-symbolic", "Store"),
    (4, "tag-add-symbolic", "Discounts"),
];

#[derive(Default)]
pub struct DeckState {
    pub shelf_anim_seq: u64,
    pub shelf_slide_dir: f32,
    pub menu_anim_seq: u64,
    pub qam_anim_seq: u64,
    pub menu_open: bool,
    pub menu_focus: usize,
    pub menu_scroll: ScrollHandle,
    pub qam_open: bool,
    pub qam_focus: usize,
    pub qam_scroll: ScrollHandle,
    pub qam_fps_index: usize,
    pub qam_mangohud_hidden: bool,
    pub qam_audio: Option<raesir_backend::overlay::audio::AudioState>,
    pub power_confirm: Option<PowerAction>,
    pub system_status: SystemStatus,
    pub status_task: Option<Task<()>>,
}

const DECK_MENU_ITEMS: [(&str, &str); 6] = [
    ("all", "Library"),
    ("install", "Downloads"),
    ("users", "Friends"),
    ("trending", "Stats"),
    ("wifi", "LAN Share"),
    ("menu", "Settings"),
];

const POWER_ACTIONS: [(PowerAction, &str); 4] = [
    (PowerAction::Sleep, "moon"),
    (PowerAction::DesktopMode, "monitor"),
    (PowerAction::Reboot, "rotate-cw"),
    (PowerAction::Shutdown, "power"),
];

pub fn step_access(current: u8, delta: isize) -> u8 {
    let len = CONSOLE_TABS.len() as isize;
    ((current as isize + delta).rem_euclid(len)) as u8
}

impl Launcher {
    pub(crate) fn start_deck_status_polling(&mut self, cx: &mut Context<Self>) {
        if self.deck.status_task.is_some() {
            return;
        }
        self.deck.status_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let status = cx
                    .background_executor()
                    .spawn(async { raesir_backend::overlay::system::read_system_status() })
                    .await;
                let ok = this
                    .update(cx, |this, cx| {
                        if this.deck.system_status != status {
                            this.deck.system_status = status;
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(5))
                    .await;
            }
        }));
    }

    pub(crate) fn set_console_access(&mut self, access: u8, cx: &mut Context<Self>) {
        let target = access.min((CONSOLE_TABS.len() - 1) as u8);
        if self.access != target {
            let len = CONSOLE_TABS.len() as isize;
            let diff = (target as isize - self.access as isize).rem_euclid(len);
            let going_right = diff > 0 && diff <= len / 2;
            self.deck.shelf_slide_dir = if going_right { 1.0 } else { -1.0 };
            self.deck.shelf_anim_seq = self.deck.shelf_anim_seq.wrapping_add(1);
            self.feedback(
                if going_right {
                    UiSound::TabRight
                } else {
                    UiSound::TabLeft
                },
                HapticCue::Tab,
            );
        }
        self.deck.menu_open = false;
        self.deck.power_confirm = None;
        self.access = target;
        if matches!(target, 3 | 4) {
            self.status = 0;
            self.os = 0;
            self.previous_status = None;
        } else if target == 1
            && self.os == 0
            && self.store.is_some_and(|s| crate::STORES[s] == "xbox")
        {
            self.status = 0;
        }
        self.filter(cx);
        self.desktop_pad.focus = crate::desktop_pad::DesktopFocus::Grid(0);
        self.desktop_pad.last_grid = 0;
    }

    pub(crate) fn step_console_access(&mut self, delta: isize, cx: &mut Context<Self>) {
        let next = step_access(self.access, delta);
        self.set_console_access(next, cx);
    }

    pub(crate) fn on_deck_menu_pad(
        &mut self,
        pad: Pad,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_running = self.active_running_game().is_some();
        let total = usize::from(has_running) + DECK_MENU_ITEMS.len() + POWER_ACTIONS.len();
        if let Some(action) = self.deck.power_confirm {
            match pad {
                Pad::A => {
                    self.deck.power_confirm = None;
                    self.feedback(UiSound::Confirm, HapticCue::Confirm);
                    self.trigger_power_action(action, cx);
                }
                Pad::B | Pad::Start => {
                    self.deck.power_confirm = None;
                    self.feedback(UiSound::Back, HapticCue::Back);
                    cx.notify();
                }
                _ => {}
            }
            return;
        }
        match pad {
            Pad::Up | Pad::Left => {
                self.deck.menu_focus = if self.deck.menu_focus == 0 {
                    total - 1
                } else {
                    self.deck.menu_focus - 1
                };
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::Down | Pad::Right => {
                self.deck.menu_focus = (self.deck.menu_focus + 1) % total;
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::ScrollUp => {
                let offset = self.deck.menu_scroll.offset();
                self.deck
                    .menu_scroll
                    .set_offset(point(offset.x, (offset.y + px(72.)).min(px(0.))));
                cx.notify();
            }
            Pad::ScrollDown => {
                let offset = self.deck.menu_scroll.offset();
                self.deck
                    .menu_scroll
                    .set_offset(point(offset.x, offset.y - px(72.)));
                cx.notify();
            }
            Pad::B | Pad::Start => {
                self.deck.menu_open = false;
                self.feedback(UiSound::Close, HapticCue::Back);
                cx.notify();
            }
            Pad::A => {
                self.feedback(UiSound::Confirm, HapticCue::Confirm);
                let mut idx = self.deck.menu_focus;
                if has_running {
                    if idx == 0 {
                        if let Some((game, _)) = self.active_running_game() {
                            self.quit_running_game(game.key.clone(), cx);
                        }
                        self.deck.menu_open = false;
                        cx.notify();
                        return;
                    }
                    idx -= 1;
                }
                if idx < DECK_MENU_ITEMS.len() {
                    self.deck.menu_open = false;
                    match idx {
                        0 => {
                            self.details = None;
                            self.mods = None;
                            cx.notify();
                        }
                        1 => {
                            self.toggle_downloads(cx);
                            if self.downloads_open {
                                self.desktop_pad.enter_downloads();
                            }
                        }
                        2 => self.toggle_friends(cx),
                        3 => self.open_statistics(cx),
                        4 => self.open_lan_share_modal(cx),
                        5 => {
                            self.menu = true;
                            self.refresh_steam_shader_settings(cx);
                            self.desktop_pad.enter_settings();
                            cx.notify();
                        }
                        _ => {}
                    }
                } else {
                    let p_idx = idx - DECK_MENU_ITEMS.len();
                    if let Some(&(action, _)) = POWER_ACTIONS.get(p_idx) {
                        self.request_power_action(action, cx);
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn request_power_action(&mut self, action: PowerAction, cx: &mut Context<Self>) {
        if matches!(action, PowerAction::Reboot | PowerAction::Shutdown)
            && self.deck.power_confirm != Some(action)
        {
            self.deck.power_confirm = Some(action);
            cx.notify();
            return;
        }
        self.deck.power_confirm = None;
        self.trigger_power_action(action, cx);
    }

    fn trigger_power_action(&mut self, action: PowerAction, cx: &mut Context<Self>) {
        self.deck.menu_open = false;
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { run_power_action(action) })
                .await;
            if let Err(err) = res {
                this.update(cx, |this, cx| {
                    this.notice(err, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    pub(crate) fn toggle_deck_qam(&mut self, cx: &mut Context<Self>) {
        self.deck.qam_open = !self.deck.qam_open;
        if self.deck.qam_open {
            self.deck.menu_open = false;
            self.deck.qam_focus = 0;
            self.deck.qam_anim_seq = self.deck.qam_anim_seq.wrapping_add(1);
            self.feedback(UiSound::Open, HapticCue::Open);
            cx.spawn(async move |this, cx| {
                let (sys, audio) = cx
                    .background_executor()
                    .spawn(async {
                        (
                            raesir_backend::overlay::system::read_system_status(),
                            raesir_backend::overlay::audio::read(&[]),
                        )
                    })
                    .await;
                this.update(cx, |this, cx| {
                    this.deck.system_status = sys;
                    this.deck.qam_audio = audio;
                    cx.notify();
                })
                .ok();
            })
            .detach();
        } else {
            self.feedback(UiSound::Close, HapticCue::Back);
        }
        cx.notify();
    }

    pub(crate) fn on_deck_qam_pad(
        &mut self,
        pad: Pad,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let has_brightness = self.deck.system_status.brightness_percent.is_some();
        let has_audio = self.deck.qam_audio.is_some();
        let mut rows: Vec<&'static str> =
            vec!["airplane", "offline", "wifi", "bluetooth", "lan_share"];
        if has_brightness {
            rows.push("brightness");
        }
        #[cfg(target_os = "linux")]
        {
            rows.push("fps");
            rows.push("mangohud");
        }
        if has_audio {
            rows.push("volume");
            rows.push("mic");
        }
        rows.push("replay");
        rows.push("screenshot");
        let count = rows.len().max(1);
        let cur = self.deck.qam_focus.min(count - 1);
        match pad {
            Pad::Up => {
                self.deck.qam_focus = if cur == 0 { count - 1 } else { cur - 1 };
                self.deck.qam_scroll.scroll_to_item(self.deck.qam_focus);
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::Down => {
                self.deck.qam_focus = (cur + 1) % count;
                self.deck.qam_scroll.scroll_to_item(self.deck.qam_focus);
                self.feedback(UiSound::Move, HapticCue::Tick);
                cx.notify();
            }
            Pad::ScrollUp => {
                let offset = self.deck.qam_scroll.offset();
                self.deck
                    .qam_scroll
                    .set_offset(point(offset.x, (offset.y + px(72.)).min(px(0.))));
                cx.notify();
            }
            Pad::ScrollDown => {
                let offset = self.deck.qam_scroll.offset();
                self.deck
                    .qam_scroll
                    .set_offset(point(offset.x, offset.y - px(72.)));
                cx.notify();
            }
            Pad::B | Pad::Select => {
                self.deck.qam_open = false;
                self.feedback(UiSound::Close, HapticCue::Back);
                cx.notify();
            }
            Pad::Left | Pad::Right => {
                self.feedback(UiSound::Move, HapticCue::Tick);
                let delta: i32 = if pad == Pad::Left { -1 } else { 1 };
                match rows[cur] {
                    "brightness" => {
                        if let Some(pct) = self.deck.system_status.brightness_percent {
                            let next = (pct as i32 + delta * 10).clamp(5, 100) as u8;
                            self.deck.system_status.brightness_percent = Some(next);
                            cx.background_executor()
                                .spawn(async move {
                                    let _ = raesir_backend::overlay::system::set_brightness_percent(
                                        next,
                                    );
                                })
                                .detach();
                            cx.notify();
                        }
                    }
                    #[cfg(target_os = "linux")]
                    "fps" => {
                        let presets = raesir_backend::overlay::linux_tools::FPS_LIMIT_PRESETS;
                        let next = (self.deck.qam_fps_index as i32 + delta)
                            .clamp(0, presets.len() as i32 - 1) as usize;
                        self.deck.qam_fps_index = next;
                        let limit = presets[next];
                        let hidden = self.deck.qam_mangohud_hidden;
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::linux_tools::set_live_fps_limit(
                                    &[],
                                    limit,
                                    hidden,
                                );
                            })
                            .detach();
                        cx.notify();
                    }
                    "volume" => {
                        if let Some(audio) = self.deck.qam_audio.as_mut() {
                            let next = (audio.volume as i32 + delta * 5).clamp(0, 100) as u16;
                            audio.volume = next;
                            cx.background_executor()
                                .spawn(async move {
                                    raesir_backend::overlay::audio::set_master_volume(next);
                                })
                                .detach();
                            cx.notify();
                        }
                    }
                    _ => {}
                }
            }
            Pad::A => {
                self.feedback(UiSound::Confirm, HapticCue::Confirm);
                match rows[cur] {
                    "airplane" => {
                        let enabling = !self.deck.system_status.airplane_mode;
                        self.deck.system_status.airplane_mode = enabling;
                        if enabling {
                            self.deck.system_status.network = NetworkStatus::Offline;
                            self.deck.system_status.wifi_connected = false;
                            self.deck.system_status.bluetooth_powered = Some(false);
                        }
                        cx.background_executor()
                            .spawn(async move {
                                let _ =
                                    raesir_backend::overlay::system::toggle_airplane_mode(enabling);
                            })
                            .detach();
                        cx.notify();
                    }
                    "offline" => {
                        let going_offline =
                            self.deck.system_status.network != NetworkStatus::Offline;
                        self.deck.system_status.network = if going_offline {
                            NetworkStatus::Offline
                        } else {
                            NetworkStatus::Wifi
                        };
                        self.deck.system_status.wifi_connected = !going_offline;
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::system::toggle_offline_mode(
                                    going_offline,
                                );
                            })
                            .detach();
                        cx.notify();
                    }
                    "wifi" => {
                        let target = !self.deck.system_status.wifi_connected;
                        self.deck.system_status.wifi_connected = target;
                        self.deck.system_status.network = if target {
                            NetworkStatus::Wifi
                        } else {
                            NetworkStatus::Offline
                        };
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::system::toggle_wifi(target);
                            })
                            .detach();
                        cx.notify();
                    }
                    "bluetooth" => {
                        let target = !self.deck.system_status.bluetooth_powered.unwrap_or(false);
                        self.deck.system_status.bluetooth_powered = Some(target);
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::system::toggle_bluetooth(target);
                            })
                            .detach();
                        cx.notify();
                    }
                    "lan_share" => {
                        self.toggle_lan_share(cx);
                    }
                    #[cfg(target_os = "linux")]
                    "mangohud" => {
                        self.deck.qam_mangohud_hidden = !self.deck.qam_mangohud_hidden;
                        let hidden = self.deck.qam_mangohud_hidden;
                        let limit = raesir_backend::overlay::linux_tools::FPS_LIMIT_PRESETS
                            [self.deck.qam_fps_index];
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::linux_tools::set_mangohud_override(
                                    Some(&raesir_backend::overlay::linux_tools::MangoHudOverride {
                                        hidden,
                                        fps_limit: (limit > 0).then_some(limit),
                                    }),
                                );
                            })
                            .detach();
                        cx.notify();
                    }
                    "mic" => {
                        if let Some(audio) = self.deck.qam_audio.as_mut() {
                            let next = !audio.mic_muted.unwrap_or(false);
                            audio.mic_muted = Some(next);
                            cx.background_executor()
                                .spawn(async move {
                                    raesir_backend::overlay::audio::set_mic_muted(next);
                                })
                                .detach();
                            cx.notify();
                        }
                    }
                    "replay" => {
                        self.deck.qam_open = false;
                        self.trigger_save_replay(cx);
                    }
                    "screenshot" => {
                        self.deck.qam_open = false;
                        self.trigger_screenshot(cx);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    pub(crate) fn render_deck_qam(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sys = &self.deck.system_status;
        let focus = self.deck.qam_focus;
        let mut slot = 0usize;
        let mut next_focused = || {
            let hit = focus == slot;
            slot += 1;
            hit
        };
        let row_box = |id: &'static str, focused: bool| {
            div()
                .id(id)
                .w_full()
                .flex_none()
                .rounded(rems(0.85))
                .border_2()
                .border_color(if focused {
                    rgba(theme::FOCUS_RING)
                } else {
                    rgba(0x00000000)
                })
                .px(rems(0.8))
                .py(rems(0.42))
                .flex()
                .items_center()
                .justify_between()
                .gap(rems(0.55))
                .cursor_pointer()
                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                .bg(if focused {
                    rgba(theme::FOCUSED)
                } else {
                    rgba(theme::INK_ELEVATED)
                })
        };

        let airplane_focused = next_focused();
        let offline_focused = next_focused();
        let wifi_focused = next_focused();
        let bt_focused = next_focused();
        let lan_focused = next_focused();
        let bright_focused = sys.brightness_percent.map(|pct| (pct, next_focused()));
        #[cfg(target_os = "linux")]
        let fps_focused = next_focused();
        #[cfg(target_os = "linux")]
        let mh_focused = next_focused();
        let audio_rows = self.deck.qam_audio.as_ref().map(|a| {
            let v_f = next_focused();
            let m_f = next_focused();
            (a.volume, a.mic_muted.unwrap_or(false), v_f, m_f)
        });
        let replay_focused = next_focused();
        let shot_focused = next_focused();

        let airplane_on = sys.airplane_mode;
        let offline_on = sys.network == NetworkStatus::Offline;
        let wifi_on = sys.wifi_connected;
        let bt_on = sys.bluetooth_powered.unwrap_or(false);
        let lan_status = self.backend.lan_share_status();
        let lan_on = lan_status.running;
        let lan_addr = lan_status
            .urls
            .first()
            .map(|u| u.trim_start_matches("http://").to_owned());

        let qam_anim_seq = self.deck.qam_anim_seq;
        let rows_list = div()
            .id("deck-qam-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.deck.qam_scroll)
            .flex()
            .flex_col()
            .gap(rems(0.4))
            .child(
                row_box("deck-qam-airplane", airplane_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("plane").size(rems(1.15)))
                            .child("Airplane Mode"),
                    )
                    .child(theme::filament_switch(airplane_on, true))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let enabling = !this.deck.system_status.airplane_mode;
                        this.deck.system_status.airplane_mode = enabling;
                        if enabling {
                            this.deck.system_status.network = NetworkStatus::Offline;
                            this.deck.system_status.wifi_connected = false;
                            this.deck.system_status.bluetooth_powered = Some(false);
                        }
                        cx.background_executor()
                            .spawn(async move {
                                let _ =
                                    raesir_backend::overlay::system::toggle_airplane_mode(enabling);
                            })
                            .detach();
                        cx.notify();
                    })),
            )
            .child(
                row_box("deck-qam-offline", offline_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("wifi-off").size(rems(1.15)))
                            .child("Offline Mode"),
                    )
                    .child(theme::filament_switch(offline_on, true))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let going_offline =
                            this.deck.system_status.network != NetworkStatus::Offline;
                        this.deck.system_status.network = if going_offline {
                            NetworkStatus::Offline
                        } else {
                            NetworkStatus::Wifi
                        };
                        this.deck.system_status.wifi_connected = !going_offline;
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::system::toggle_offline_mode(
                                    going_offline,
                                );
                            })
                            .detach();
                        cx.notify();
                    })),
            )
            .child(
                row_box("deck-qam-wifi", wifi_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("wifi").size(rems(1.15)))
                            .child("Wi-Fi"),
                    )
                    .child(theme::filament_switch(wifi_on, true))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let target = !this.deck.system_status.wifi_connected;
                        this.deck.system_status.wifi_connected = target;
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::system::toggle_wifi(target);
                            })
                            .detach();
                        cx.notify();
                    })),
            )
            .child(
                row_box("deck-qam-bt", bt_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("bluetooth").size(rems(1.15)))
                            .child("Bluetooth"),
                    )
                    .child(theme::filament_switch(bt_on, true))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let target = !this.deck.system_status.bluetooth_powered.unwrap_or(false);
                        this.deck.system_status.bluetooth_powered = Some(target);
                        cx.background_executor()
                            .spawn(async move {
                                let _ = raesir_backend::overlay::system::toggle_bluetooth(target);
                            })
                            .detach();
                        cx.notify();
                    })),
            )
            .child(
                row_box("deck-qam-lan-share", lan_focused)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(icon("cloud").size(rems(1.15)).when(lan_on, |i| {
                                        i.text_color(rgb(0x8be0b0))
                                    }))
                                    .child("LAN Share"),
                            )
                            .when_some(lan_addr, |d, addr| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .text_color(rgb(0x8be0b0))
                                        .child(addr),
                                )
                            }),
                    )
                    .child(theme::filament_switch(lan_on, true))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_lan_share(cx);
                    })),
            )
            .when_some(bright_focused, |d, (pct, focused)| {
                d.child(
                    row_box("deck-qam-brightness", focused)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(rems(0.55))
                                .child(icon("sun").size(rems(1.15)))
                                .child("Brightness"),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT_HI))
                                .child(format!("{pct}%")),
                        ),
                )
            })
            .map(|d| {
                #[cfg(target_os = "linux")]
                {
                    let presets = raesir_backend::overlay::linux_tools::FPS_LIMIT_PRESETS;
                    let limit = presets[self.deck.qam_fps_index];
                    let fps_label = if limit == 0 {
                        "Uncapped".to_owned()
                    } else {
                        format!("{limit} FPS")
                    };
                    let mh_on = !self.deck.qam_mangohud_hidden;
                    d.child(
                        row_box("deck-qam-fps", fps_focused)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(icon("zap").size(rems(1.15)))
                                    .child("FPS Limit"),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if limit > 0 {
                                        rgb(theme::ACCENT_HI)
                                    } else {
                                        rgb(theme::TEXT_MID)
                                    })
                                    .child(fps_label),
                            ),
                    )
                    .child(
                        row_box("deck-qam-mangohud", mh_focused)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(rems(0.55))
                                    .child(icon("gauge").size(rems(1.15)))
                                    .child("MangoHud"),
                            )
                            .child(theme::filament_switch(mh_on, true))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.deck.qam_mangohud_hidden = !this.deck.qam_mangohud_hidden;
                                cx.notify();
                            })),
                    )
                }
                #[cfg(not(target_os = "linux"))]
                {
                    d
                }
            })
            .when_some(audio_rows, |d, (vol, mic_muted, v_f, m_f)| {
                d.child(
                    row_box("deck-qam-vol", v_f)
                        .child("Volume")
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::TEXT_HI))
                                .child(format!("{vol}%")),
                        ),
                )
                .child(
                    row_box("deck-qam-mic", m_f)
                        .child("Microphone")
                        .child(theme::filament_switch(!mic_muted, true)),
                )
            })
            .child(
                row_box("deck-qam-replay", replay_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("camera").size(rems(1.15)))
                            .child("Save Replay"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.deck.qam_open = false;
                        this.trigger_save_replay(cx);
                    })),
            )
            .child(
                row_box("deck-qam-shot", shot_focused)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.55))
                            .child(icon("camera").size(rems(1.15)))
                            .child("Screenshot"),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.deck.qam_open = false;
                        this.trigger_screenshot(cx);
                    })),
            );

        let panel = theme::ink_panel()
            .absolute()
            .top(rems(4.1))
            .bottom(rems(0.9))
            .right(rems(1.0))
            .w(rems(22.5))
            .rounded(rems(1.35))
            .p(rems(0.85))
            .flex()
            .flex_col()
            .gap(rems(0.55))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(rems(0.2))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(rems(0.5))
                            .child(icon("gauge").size(rems(1.2)).text_color(rgb(theme::ACCENT)))
                            .child(
                                div()
                                    .text_size(rems(1.25))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(theme::TEXT_HI))
                                    .child("Quick Access"),
                            ),
                    )
                    .child(
                        div()
                            .id("deck-qam-close")
                            .cursor_pointer()
                            .child(glyph_badge(self.gamepad_family, Pad::B))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.deck.qam_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(rows_list)
            .with_animation(
                ("deck-qam-in", qam_anim_seq),
                Animation::new(millis(200)).with_easing(ease_out_quint()),
                |panel, p| {
                    panel
                        .opacity(0.35 + 0.65 * p)
                        .mr(rems(-(1.0 - p) * 14.0))
                },
            );

        div()
            .id("deck-qam-scrim")
            .absolute()
            .inset_0()
            .bg(rgba(theme::SCRIM))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.deck.qam_open = false;
                    cx.notify();
                }),
            )
            .child(panel)
    }

    pub(crate) fn render_deck_menu(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let running = self.active_running_game();
        let has_running = running.is_some();
        let focus = self.deck.menu_focus;
        let power_confirm = self.deck.power_confirm;
        let menu_anim_seq = self.deck.menu_anim_seq;

        let panel = theme::ink_panel()
            .absolute()
            .top(rems(4.1))
            .bottom(rems(0.9))
            .left(rems(1.0))
            .w(rems(19.5))
            .rounded(rems(1.35))
            .p(rems(0.85))
            .flex()
            .flex_col()
            .gap(rems(0.65))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .when_some(running, |d, (game, _)| {
                let stop_key = game.key.clone();
                let active_focused = focus == 0;
                d.child(
                    div()
                        .id("deck-menu-running")
                        .rounded(rems(1.05))
                        .border_2()
                        .border_color(if active_focused {
                            rgba(theme::FOCUS_RING)
                        } else {
                            rgba(0x00000000)
                        })
                        .bg(if active_focused {
                            rgba(theme::FOCUSED)
                        } else {
                            rgba(theme::INK_ELEVATED)
                        })
                        .p(rems(0.7))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(rems(0.6))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(theme::TEXT_HI))
                                        .child(game.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .text_color(rgb(0x8be0b0))
                                        .child("Running"),
                                ),
                        )
                        .child(
                            div()
                                .id("deck-menu-quit-game")
                                .size(rems(2.5))
                                .rounded_full()
                                .bg(rgba(theme::DANGER_SOFT))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .child(icon("close").size(rems(1.15)).text_color(rgb(theme::DANGER)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.quit_running_game(stop_key.clone(), cx);
                                    this.deck.menu_open = false;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(rems(0.25))
                    .children(DECK_MENU_ITEMS.iter().enumerate().map(|(i, &(ic, label))| {
                        let item_idx = usize::from(has_running) + i;
                        let is_focused = focus == item_idx;
                        div()
                            .id(("deck-menu-nav", i))
                            .rounded(rems(0.85))
                            .border_2()
                            .border_color(if is_focused {
                                rgba(theme::FOCUS_RING)
                            } else {
                                rgba(0x00000000)
                            })
                            .px(rems(0.8))
                            .py(rems(0.5))
                            .flex()
                            .items_center()
                            .gap(rems(0.75))
                            .cursor_pointer()
                            .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(is_focused, |d| {
                                d.bg(rgba(theme::FOCUSED)).text_color(rgb(theme::TEXT_HI))
                            })
                            .when(!is_focused, |d| {
                                d.text_color(rgb(theme::TEXT_MID))
                                    .hover(|s| s.bg(rgba(0xffffff14)))
                            })
                            .child(icon(ic).size(rems(1.25)))
                            .child(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.deck.menu_open = false;
                                match i {
                                    0 => {
                                        this.details = None;
                                        this.mods = None;
                                        cx.notify();
                                    }
                                    1 => this.toggle_downloads(cx),
                                    2 => this.toggle_friends(cx),
                                    3 => this.open_statistics(cx),
                                    4 => this.open_lan_share_modal(cx),
                                    5 => {
                                        this.menu = true;
                                        this.refresh_steam_shader_settings(cx);
                                        this.desktop_pad.enter_settings();
                                        cx.notify();
                                    }
                                    _ => {}
                                }
                            }))
                    })),
            )
            .when_some(power_confirm, |d, action| {
                d.child(
                    div()
                        .rounded(rems(0.95))
                        .bg(rgba(theme::DANGER_SOFT))
                        .p(rems(0.75))
                        .flex()
                        .flex_col()
                        .gap(rems(0.45))
                        .child(
                            div()
                                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme::TEXT_HI))
                                .child(format!("Confirm {}?", action.label())),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(rems(0.5))
                                .child(
                                    div()
                                        .id("deck-power-confirm-yes")
                                        .flex_1()
                                        .py(rems(0.45))
                                        .rounded_full()
                                        .bg(rgb(theme::DANGER))
                                        .text_color(rgb(0x141618))
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .font_weight(FontWeight::BOLD)
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .child("Yes")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.deck.power_confirm = None;
                                            this.trigger_power_action(action, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("deck-power-confirm-no")
                                        .flex_1()
                                        .py(rems(0.45))
                                        .rounded_full()
                                        .bg(rgba(0xffffff1a))
                                        .text_color(rgb(theme::TEXT_HI))
                                        .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .flex()
                                        .justify_center()
                                        .cursor_pointer()
                                        .child("No")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.deck.power_confirm = None;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .mt_auto()
                    .grid()
                    .grid_cols(4)
                    .gap(rems(0.45))
                    .children(POWER_ACTIONS.iter().enumerate().map(|(i, &(action, ic))| {
                        let item_idx = usize::from(has_running) + DECK_MENU_ITEMS.len() + i;
                        let is_focused = focus == item_idx;
                        let danger = action == PowerAction::Shutdown;
                        div()
                            .id(("deck-power", i))
                            .h(rems(3.2))
                            .rounded(rems(0.95))
                            .border_2()
                            .border_color(if is_focused {
                                rgba(theme::FOCUS_RING)
                            } else {
                                rgba(0x00000000)
                            })
                            .bg(if is_focused {
                                rgb(theme::TEXT_HI)
                            } else if danger {
                                rgba(theme::DANGER_SOFT)
                            } else {
                                rgba(theme::INK_ELEVATED)
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon(ic).size(rems(1.3)).text_color(if is_focused {
                                rgb(0x141618)
                            } else if danger {
                                rgb(theme::DANGER)
                            } else {
                                rgb(theme::TEXT_HI)
                            }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.request_power_action(action, cx);
                            }))
                    })),
            )
            .with_animation(
                ("deck-menu-in", menu_anim_seq),
                Animation::new(millis(200)).with_easing(ease_out_quint()),
                |panel, p| {
                    panel
                        .opacity(0.35 + 0.65 * p)
                        .ml(rems(-(1.0 - p) * 14.0))
                },
            );

        div()
            .id("deck-menu-scrim")
            .absolute()
            .inset_0()
            .bg(rgba(theme::SCRIM))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.deck.menu_open = false;
                    this.deck.power_confirm = None;
                    cx.notify();
                }),
            )
            .child(panel)
    }
}

pub(crate) fn render_deck_topbar(
    access: u8,
    family: GlyphFamily,
    status: &SystemStatus,
    downloads: Option<String>,
    filters_open: bool,
    has_active_filters: bool,
    filters_bounds: std::rc::Rc<std::cell::Cell<Bounds<Pixels>>>,
    owner: WeakEntity<Launcher>,
) -> Div {
    let nav_owner = owner.clone();
    let search_owner = owner.clone();
    let filter_owner = owner.clone();
    let qam_owner = owner.clone();
    let menu_owner = owner.clone();
    let dl_owner = owner;

    let left_nav = pill()
        .h(rems(BAR_HEIGHT))
        .px(rems(0.55))
        .gap(rems(0.25))
        .child(glyph_badge(family, Pad::LB).mr(rems(0.1)))
        .children(CONSOLE_TABS.into_iter().map(|(tab_access, ic, _)| {
            let active = tab_access == access;
            let o = nav_owner.clone();
            div()
                .id(("deck-tab", tab_access as usize))
                .size(rems(2.3))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(active, |d| d.bg(rgba(0xffffff2c)))
                .when(!active, |d| d.hover(|s| s.bg(rgba(0xffffff18))))
                .child(icon(ic).size(rems(1.25)).text_color(if active {
                    rgb(theme::TEXT_HI)
                } else {
                    rgb(theme::TEXT_MID)
                }))
                .on_click(move |_, _, cx| {
                    o.update(cx, |this, cx| this.set_console_access(tab_access, cx))
                        .ok();
                })
        }))
        .child(glyph_badge(family, Pad::RB).ml(rems(0.1)));

    let search_pill = pill()
        .id("deck-search-pill")
        .h(rems(BAR_HEIGHT))
        .px(rems(0.65))
        .gap(rems(0.45))
        .cursor_pointer()
        .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
        .child(icon("search").size(rems(1.2)))
        .child(glyph_badge(family, Pad::Y))
        .on_click(move |_, window, cx| {
            search_owner
                .update(cx, |this, cx| {
                    this.open_pad_search(window, cx);
                })
                .ok();
        });

    let filter_pill = pill()
        .id("deck-filter-pill")
        .h(rems(BAR_HEIGHT))
        .px(rems(0.65))
        .gap(rems(0.45))
        .cursor_pointer()
        .when(filters_open || has_active_filters, |d| {
            d.bg(rgba(theme::SELECTED))
        })
        .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
        .on_prepaint(move |paint, _, _| {
            filters_bounds.set(paint.bounds);
        })
        .child(icon("filters").size(rems(1.15)).when(has_active_filters, |i| {
            i.text_color(rgb(theme::ACCENT_HI))
        }))
        .child(glyph_badge(family, Pad::X))
        .on_click(move |_, _, cx| {
            filter_owner
                .update(cx, |this, cx| {
                    this.toggle_filters(cx);
                })
                .ok();
        });

    let sys_pill = pill()
        .h(rems(BAR_HEIGHT))
        .px(rems(0.65))
        .gap(rems(0.6))
        .when_some(downloads, |d, label| {
            let o = dl_owner.clone();
            d.child(
                div()
                    .id("deck-dl-pill")
                    .flex()
                    .items_center()
                    .gap(rems(0.3))
                    .cursor_pointer()
                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                    .text_color(rgb(theme::ACCENT_HI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon("install").size(rems(1.15)).text_color(rgb(theme::ACCENT_HI)))
                    .when(!label.is_empty(), |d| d.child(label))
                    .on_click(move |_, _, cx| {
                        o.update(cx, |this, cx| this.toggle_downloads(cx)).ok();
                    }),
            )
        })
        .when(!status.airplane_mode && status.bluetooth_powered == Some(true), |d| {
            let o = qam_owner.clone();
            d.child(
                div()
                    .id("deck-bluetooth")
                    .cursor_pointer()
                    .child(icon("bluetooth").size(rems(1.15)).text_color(rgb(0x8ec5ff)))
                    .on_click(move |_, _, cx| {
                        o.update(cx, |this, cx| this.toggle_deck_qam(cx)).ok();
                    }),
            )
        })
        .child({
            let o = qam_owner.clone();
            let (net_icon, net_color) = if status.airplane_mode {
                ("plane", rgb(theme::ACCENT))
            } else {
                match status.network {
                    NetworkStatus::Wifi => ("wifi", rgb(theme::TEXT_HI)),
                    NetworkStatus::Ethernet => ("ethernet-port", rgb(theme::TEXT_HI)),
                    NetworkStatus::Offline => ("wifi-off", rgb(theme::ACCENT)),
                }
            };
            div()
                .id("deck-network")
                .cursor_pointer()
                .child(icon(net_icon).size(rems(1.2)).text_color(net_color))
                .on_click(move |_, _, cx| {
                    o.update(cx, |this, cx| this.toggle_deck_qam(cx)).ok();
                })
        })
        .when_some(status.battery_percent, |d, pct| {
            let o = qam_owner.clone();
            let bat_icon = if status.battery_charging {
                "battery-charging"
            } else if pct >= 65 {
                "battery-full"
            } else if pct >= 25 {
                "battery-medium"
            } else {
                "battery-low"
            };
            let bat_color = if status.battery_charging {
                rgb(0x8be0b0)
            } else if pct <= 20 {
                rgb(theme::DANGER)
            } else {
                rgb(theme::TEXT_HI)
            };
            d.child(
                div()
                    .id("deck-battery")
                    .flex()
                    .items_center()
                    .gap(rems(0.3))
                    .cursor_pointer()
                    .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(bat_color)
                    .child(icon(bat_icon).size(rems(1.25)).text_color(bat_color))
                    .child(format!("{pct}%"))
                    .on_click(move |_, _, cx| {
                        o.update(cx, |this, cx| this.toggle_deck_qam(cx)).ok();
                    }),
            )
        })
        .child(
            div()
                .id("deck-clock")
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(rems(0.45))
                .text_size(rems(crate::CARD_TITLE_FONT_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT_HI))
                .child(status.clock_hhmm.clone())
                .child(glyph_badge(family, Pad::Select))
                .on_click(move |_, _, cx| {
                    qam_owner
                        .update(cx, |this, cx| this.toggle_deck_qam(cx))
                        .ok();
                }),
        );

    let menu_pill = pill()
        .id("deck-menu-btn")
        .h(rems(BAR_HEIGHT))
        .px(rems(0.65))
        .gap(rems(0.45))
        .cursor_pointer()
        .hover(|s| s.bg(rgba(theme::BAR_BG_ACTIVE)))
        .child(icon("menu").size(rems(1.2)))
        .child(glyph_badge(family, Pad::Start))
        .on_click(move |_, _, cx| {
            menu_owner
                .update(cx, |this, cx| {
                    this.deck.menu_open = !this.deck.menu_open;
                    this.deck.menu_focus = 0;
                    this.deck.power_confirm = None;
                    if this.deck.menu_open {
                        this.deck.menu_anim_seq = this.deck.menu_anim_seq.wrapping_add(1);
                    }
                    cx.notify();
                })
                .ok();
        });

    crate::header::bar()
        .h(rems(BAR_HEIGHT))
        .items_center()
        .child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .child(left_nav)
                .child(search_pill)
                .child(filter_pill),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(rems(0.5))
                .child(sys_pill)
                .child(menu_pill),
        )
}

#[cfg(test)]
mod tests {
    use super::step_access;

    #[test]
    fn console_tabs_step_cyclically_across_all_five_sections() {
        assert_eq!(step_access(0, 1), 1);
        assert_eq!(step_access(0, -1), 4);
        assert_eq!(step_access(4, 1), 0);
        assert_eq!(step_access(2, -1), 1);
    }
}
