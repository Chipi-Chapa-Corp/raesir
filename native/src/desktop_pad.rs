use crate::{
    Launcher, STORES,
    console::{ShelfTab, feedback::UiSound},
    gamepad::{HapticCue, Pad},
    library::CompatibilityBadge,
};
use gpui::{prelude::*, *};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderTarget {
    AllStores,
    Store(usize),
    Access(u8),
    Search,
    Downloads,
    Status(u8),
    AllVerification,
    Verification(CompatibilityBadge),
    Os(u8),
    Filters,
    ClearFilters,
    Friends,
    Statistics,
    Refresh,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopFocus {
    Grid(usize),
    Header(usize),
    Banner(usize),
    Settings(usize),
    GameMenu(usize),
    Confirm(usize),
    Downloads(usize),
    Providers(usize),
    Eac(usize),
    Filters(usize),
}

impl Default for DesktopFocus {
    fn default() -> Self {
        Self::Grid(0)
    }
}

#[derive(Clone, Debug, Default)]
pub struct DesktopPadState {
    pub visible: bool,
    pub focus: DesktopFocus,
    pub last_grid: usize,
}

impl DesktopPadState {
    pub fn hide(&mut self) {
        self.visible = false;
    }

    pub fn show(&mut self) {
        self.visible = true;
    }

    pub fn enter_settings(&mut self) {
        self.visible = true;
        self.focus = DesktopFocus::Settings(0);
    }

    pub fn enter_downloads(&mut self) {
        self.visible = true;
        self.focus = DesktopFocus::Downloads(0);
    }

    pub fn enter_providers(&mut self) {
        self.visible = true;
        self.focus = DesktopFocus::Providers(0);
    }

    pub fn enter_eac(&mut self) {
        self.visible = true;
        self.focus = DesktopFocus::Eac(0);
    }

    pub fn enter_confirm(&mut self) {
        self.visible = true;
        self.focus = DesktopFocus::Confirm(0);
    }

    pub fn enter_game_menu(&mut self) {
        self.visible = true;
        self.focus = DesktopFocus::GameMenu(0);
    }

    pub fn enter_filters(&mut self) {
        self.visible = true;
        self.focus = DesktopFocus::Filters(0);
    }

    pub fn return_to_grid(&mut self, total: usize) {
        self.focus = DesktopFocus::Grid(self.last_grid.min(total.saturating_sub(1)));
    }

    pub fn focused_grid(&self) -> Option<usize> {
        if !self.visible {
            return None;
        }
        match self.focus {
            DesktopFocus::Grid(idx) => Some(idx),
            _ => None,
        }
    }

    pub fn focused_header(&self) -> Option<usize> {
        if !self.visible {
            return None;
        }
        match self.focus {
            DesktopFocus::Header(idx) => Some(idx),
            _ => None,
        }
    }

    pub fn focused_banner(&self) -> Option<usize> {
        if !self.visible {
            return None;
        }
        match self.focus {
            DesktopFocus::Banner(idx) => Some(idx),
            _ => None,
        }
    }

    pub fn focused_settings(&self) -> Option<usize> {
        if !self.visible {
            return None;
        }
        match self.focus {
            DesktopFocus::Settings(idx) => Some(idx),
            _ => None,
        }
    }

    pub fn focused_game_menu(&self) -> Option<usize> {
        if !self.visible {
            return None;
        }
        match self.focus {
            DesktopFocus::GameMenu(idx) => Some(idx),
            _ => None,
        }
    }

    pub fn focused_confirm(&self) -> Option<usize> {
        if !self.visible {
            return None;
        }
        match self.focus {
            DesktopFocus::Confirm(idx) => Some(idx),
            _ => None,
        }
    }

    pub fn focused_downloads(&self) -> Option<usize> {
        if !self.visible {
            return None;
        }
        match self.focus {
            DesktopFocus::Downloads(idx) => Some(idx),
            _ => None,
        }
    }

    pub fn focused_providers(&self) -> Option<usize> {
        if !self.visible {
            return None;
        }
        match self.focus {
            DesktopFocus::Providers(idx) => Some(idx),
            _ => None,
        }
    }

    pub fn focused_eac(&self) -> Option<usize> {
        if !self.visible {
            return None;
        }
        match self.focus {
            DesktopFocus::Eac(idx) => Some(idx),
            _ => None,
        }
    }

    pub fn focused_filters(&self) -> Option<usize> {
        if !self.visible {
            return None;
        }
        match self.focus {
            DesktopFocus::Filters(idx) => Some(idx),
            _ => None,
        }
    }

    pub fn step_linear(idx: usize, len: usize, delta: isize) -> usize {
        if len == 0 {
            return 0;
        }
        (idx as isize + delta).rem_euclid(len as isize) as usize
    }

    pub fn step_main(
        &mut self,
        pad: Pad,
        total_games: usize,
        columns: usize,
        header_len: usize,
        banner_len: usize,
    ) -> bool {
        let cols = columns.max(1);
        match self.focus {
            DesktopFocus::Header(idx) => match pad {
                Pad::Left if header_len > 0 => {
                    self.focus = DesktopFocus::Header(Self::step_linear(idx, header_len, -1));
                    true
                }
                Pad::Right if header_len > 0 => {
                    self.focus = DesktopFocus::Header(Self::step_linear(idx, header_len, 1));
                    true
                }
                Pad::Down => {
                    if banner_len > 0 {
                        self.focus = DesktopFocus::Banner(0);
                        true
                    } else if total_games > 0 {
                        self.focus = DesktopFocus::Grid(self.last_grid.min(total_games - 1));
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            },
            DesktopFocus::Banner(idx) => match pad {
                Pad::Left if idx > 0 => {
                    self.focus = DesktopFocus::Banner(idx - 1);
                    true
                }
                Pad::Right if idx + 1 < banner_len => {
                    self.focus = DesktopFocus::Banner(idx + 1);
                    true
                }
                Pad::Up if header_len > 0 => {
                    self.focus = DesktopFocus::Header(0);
                    true
                }
                Pad::Down if total_games > 0 => {
                    self.focus = DesktopFocus::Grid(self.last_grid.min(total_games - 1));
                    true
                }
                _ => false,
            },
            DesktopFocus::Grid(idx) => {
                if total_games == 0 {
                    if pad == Pad::Up && banner_len > 0 {
                        self.focus = DesktopFocus::Banner(0);
                        return true;
                    }
                    if pad == Pad::Up && header_len > 0 {
                        self.focus = DesktopFocus::Header(0);
                        return true;
                    }
                    return false;
                }
                let cur = idx.min(total_games - 1);
                let next = match pad {
                    Pad::Left if cur > 0 => Some(DesktopFocus::Grid(cur - 1)),
                    Pad::Right if cur + 1 < total_games => Some(DesktopFocus::Grid(cur + 1)),
                    Pad::Up => {
                        if cur >= cols {
                            Some(DesktopFocus::Grid(cur - cols))
                        } else if banner_len > 0 {
                            Some(DesktopFocus::Banner(0))
                        } else if header_len > 0 {
                            Some(DesktopFocus::Header(0))
                        } else {
                            None
                        }
                    }
                    Pad::Down => {
                        let down = cur + cols;
                        if down < total_games {
                            Some(DesktopFocus::Grid(down))
                        } else if cur / cols < (total_games - 1) / cols {
                            Some(DesktopFocus::Grid(total_games - 1))
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let Some(target) = next {
                    if let DesktopFocus::Grid(g) = target {
                        self.last_grid = g;
                    }
                    self.focus = target;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }
}

pub fn header_targets(
    visible_stores: &[usize],
    show_verification: bool,
    has_downloads: bool,
    filters_open: bool,
    has_active_filters: bool,
) -> Vec<HeaderTarget> {
    let mut out = Vec::new();
    for i in 0..5u8 {
        out.push(HeaderTarget::Access(i));
    }
    out.push(HeaderTarget::Search);
    if has_downloads {
        out.push(HeaderTarget::Downloads);
    }
    out.push(HeaderTarget::Friends);
    out.push(HeaderTarget::Statistics);
    out.push(HeaderTarget::Filters);
    if has_active_filters {
        out.push(HeaderTarget::ClearFilters);
    }
    out.push(HeaderTarget::Refresh);
    out.push(HeaderTarget::Settings);
    if filters_open {
        if visible_stores.len() > 1 {
            out.push(HeaderTarget::AllStores);
            for &store in visible_stores {
                out.push(HeaderTarget::Store(store));
            }
        }
        if show_verification {
            out.push(HeaderTarget::AllVerification);
            for badge in CompatibilityBadge::ALL {
                out.push(HeaderTarget::Verification(badge));
            }
        }
        for i in 0..3u8 {
            out.push(HeaderTarget::Status(i));
        }
        for i in 0..4u8 {
            out.push(HeaderTarget::Os(i));
        }
    }
    out
}

impl Launcher {
    pub(crate) fn active_header_target(&self) -> Option<HeaderTarget> {
        let idx = self.desktop_pad.focused_header()?;
        let targets = header_targets(
            &self.header_state.visible_stores,
            self.header_state.show_verification,
            self.header_state.downloads.is_some(),
            self.header_state.filters_open,
            !self.header_state.active_extra_filters().is_empty(),
        );
        targets.get(idx).copied()
    }

    pub(crate) fn settings_item_count(&self) -> usize {
        use crate::settings_ui::SettingsSection;
        match self.settings_section {
            SettingsSection::General => 7 + usize::from(self.console_mode),
            SettingsSection::Performance => {
                5 + usize::from(self.show_anti_lag_setting())
                    + if self.show_steam_shader_settings() {
                        2
                    } else {
                        0
                    }
            }
            SettingsSection::Overlay => 2,
            SettingsSection::Library => 6,
            SettingsSection::Sync => {
                2 + usize::from(raesir_backend::mods::nexus_account::configured())
            }
        }
    }

    pub(crate) fn handle_modal_pad(
        &mut self,
        pad: Pad,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.lan_share_pending.is_empty() {
            match pad {
                Pad::A => self.approve_next_lan_command(cx),
                Pad::B => self.deny_next_lan_command(cx),
                _ => {}
            }
            return true;
        }

        if self.confirm.is_some() {
            let idx = self.desktop_pad.focused_confirm().unwrap_or(0);
            match pad {
                Pad::Left | Pad::Right | Pad::Up | Pad::Down => {
                    self.desktop_pad.focus = DesktopFocus::Confirm(1 - idx.min(1));
                    self.desktop_pad.show();
                    cx.notify();
                }
                Pad::A => {
                    if idx == 1
                        && let Some(target) = self.confirm.take()
                    {
                        match target {
                            crate::UninstallTarget::Game(key) => {
                                self.dispatch(key, "uninstall", cx)
                            }
                            crate::UninstallTarget::RemoveSideload(key) => {
                                self.remove_sideload_or_emulated_entry(key, cx)
                            }
                            crate::UninstallTarget::Provider(id) => {
                                self.uninstall_provider(id, cx)
                            }
                        }
                    } else {
                        self.confirm = None;
                    }
                    self.desktop_pad.return_to_grid(self.visible.len());
                    cx.notify();
                }
                Pad::B => {
                    self.confirm = None;
                    self.desktop_pad.return_to_grid(self.visible.len());
                    cx.notify();
                }
                _ => {}
            }
            return true;
        }

        if self.eac_modal.is_some() {
            let count = self.eac_action_count();
            let idx = self.desktop_pad.focused_eac().unwrap_or(0);
            match pad {
                Pad::Up | Pad::Left => {
                    self.desktop_pad.focus =
                        DesktopFocus::Eac(DesktopPadState::step_linear(idx, count.max(1), -1));
                    self.desktop_pad.show();
                    cx.notify();
                }
                Pad::Down | Pad::Right => {
                    self.desktop_pad.focus =
                        DesktopFocus::Eac(DesktopPadState::step_linear(idx, count.max(1), 1));
                    self.desktop_pad.show();
                    cx.notify();
                }
                Pad::A => {
                    self.activate_eac_action(idx, cx);
                }
                Pad::B => {
                    self.close_eac_setup(cx);
                    self.desktop_pad.return_to_grid(self.visible.len());
                }
                _ => {}
            }
            return true;
        }

        if self.providers_open {
            let count = self.providers_action_count();
            let idx = self.desktop_pad.focused_providers().unwrap_or(0);
            match pad {
                Pad::Up | Pad::Left => {
                    let next = DesktopPadState::step_linear(idx, count.max(1), -1);
                    self.desktop_pad.focus = DesktopFocus::Providers(next);
                    self.desktop_pad.show();
                    let row = next / 2;
                    self.providers_scroll
                        .set_offset(point(px(0.), px(-((row.saturating_sub(2)) as f32 * 96.))));
                    self.feedback(UiSound::Move, HapticCue::Tick);
                    cx.notify();
                }
                Pad::Down | Pad::Right => {
                    let next = DesktopPadState::step_linear(idx, count.max(1), 1);
                    self.desktop_pad.focus = DesktopFocus::Providers(next);
                    self.desktop_pad.show();
                    let row = next / 2;
                    self.providers_scroll
                        .set_offset(point(px(0.), px(-((row.saturating_sub(2)) as f32 * 96.))));
                    self.feedback(UiSound::Move, HapticCue::Tick);
                    cx.notify();
                }
                Pad::ScrollUp => {
                    let off = self.providers_scroll.offset();
                    self.providers_scroll
                        .set_offset(point(off.x, (off.y + px(110.)).min(px(0.))));
                    cx.notify();
                }
                Pad::ScrollDown => {
                    let off = self.providers_scroll.offset();
                    self.providers_scroll
                        .set_offset(point(off.x, off.y - px(110.)));
                    cx.notify();
                }
                Pad::A => {
                    self.feedback(UiSound::Confirm, HapticCue::Confirm);
                    self.activate_provider_action(idx, cx);
                }
                Pad::B => {
                    self.providers_open = false;
                    self.desktop_pad.return_to_grid(self.visible.len());
                    self.feedback(UiSound::Close, HapticCue::Back);
                    cx.notify();
                }
                _ => {}
            }
            return true;
        }

        if self.menu {
            let count = self.settings_item_count();
            let idx = self.desktop_pad.focused_settings().unwrap_or(0);
            match pad {
                Pad::Up => {
                    let next = DesktopPadState::step_linear(idx, count, -1);
                    self.desktop_pad.focus = DesktopFocus::Settings(next);
                    self.desktop_pad.show();
                    self.settings_scroll
                        .set_offset(point(px(0.), px(-((next.saturating_sub(3)) as f32 * 64.))));
                    self.feedback(UiSound::Move, HapticCue::Tick);
                    cx.notify();
                }
                Pad::Down => {
                    let next = DesktopPadState::step_linear(idx, count, 1);
                    self.desktop_pad.focus = DesktopFocus::Settings(next);
                    self.desktop_pad.show();
                    self.settings_scroll
                        .set_offset(point(px(0.), px(-((next.saturating_sub(3)) as f32 * 64.))));
                    self.feedback(UiSound::Move, HapticCue::Tick);
                    cx.notify();
                }
                Pad::ScrollUp => {
                    let off = self.settings_scroll.offset();
                    self.settings_scroll
                        .set_offset(point(off.x, (off.y + px(96.)).min(px(0.))));
                    cx.notify();
                }
                Pad::ScrollDown => {
                    let off = self.settings_scroll.offset();
                    self.settings_scroll
                        .set_offset(point(off.x, off.y - px(96.)));
                    cx.notify();
                }
                Pad::A | Pad::Left | Pad::Right => {
                    self.feedback(UiSound::Confirm, HapticCue::Confirm);
                    self.activate_settings_item(idx, window, cx);
                }
                Pad::LB | Pad::LT | Pad::RB | Pad::RT => {
                    let sections = crate::settings_ui::SettingsSection::list(
                        self.host == raesir_backend::model::Os::Linux,
                    );
                    let pos = sections
                        .iter()
                        .position(|&s| s == self.settings_section)
                        .unwrap_or(0) as isize;
                    let going_left = matches!(pad, Pad::LB | Pad::LT);
                    let delta = if going_left { -1 } else { 1 };
                    self.settings_section =
                        sections[(pos + delta).rem_euclid(sections.len() as isize) as usize];
                    if self.settings_section == crate::settings_ui::SettingsSection::Performance {
                        self.refresh_steam_shader_settings(cx);
                    }
                    self.desktop_pad.focus = DesktopFocus::Settings(0);
                    self.settings_scroll.set_offset(point(px(0.), px(0.)));
                    self.feedback(
                        if going_left {
                            UiSound::TabLeft
                        } else {
                            UiSound::TabRight
                        },
                        HapticCue::Tab,
                    );
                    cx.notify();
                }
                Pad::B | Pad::Start => {
                    self.menu = false;
                    self.desktop_pad.return_to_grid(self.visible.len());
                    self.feedback(UiSound::Close, HapticCue::Back);
                    cx.notify();
                }
                _ => {}
            }
            return true;
        }

        if self.downloads_open {
            let count = self.download_action_count();
            let idx = self.desktop_pad.focused_downloads().unwrap_or(0);
            match pad {
                Pad::Up => {
                    let next = DesktopPadState::step_linear(idx, count.max(1), -1);
                    self.desktop_pad.focus = DesktopFocus::Downloads(next);
                    self.desktop_pad.show();
                    self.download_rows.scroll_to_reveal_item(next);
                    self.feedback(UiSound::Move, HapticCue::Tick);
                    cx.notify();
                }
                Pad::Down => {
                    let next = DesktopPadState::step_linear(idx, count.max(1), 1);
                    self.desktop_pad.focus = DesktopFocus::Downloads(next);
                    self.desktop_pad.show();
                    self.download_rows.scroll_to_reveal_item(next);
                    self.feedback(UiSound::Move, HapticCue::Tick);
                    cx.notify();
                }
                Pad::ScrollUp => {
                    let cur = self.download_rows.logical_scroll_top().item_ix;
                    self.download_rows.scroll_to_reveal_item(cur.saturating_sub(1));
                    cx.notify();
                }
                Pad::ScrollDown => {
                    let cur = self.download_rows.logical_scroll_top().item_ix;
                    let max = self.download_rows.item_count().saturating_sub(1);
                    self.download_rows.scroll_to_reveal_item((cur + 1).min(max));
                    cx.notify();
                }
                Pad::A => {
                    self.feedback(UiSound::Confirm, HapticCue::Confirm);
                    self.activate_download_row(idx, cx);
                }
                Pad::X => {
                    self.feedback(UiSound::Confirm, HapticCue::Confirm);
                    self.open_download_row_details(idx, cx);
                }
                Pad::B | Pad::Select => {
                    self.close_downloads(cx);
                    self.desktop_pad.return_to_grid(self.visible.len());
                    self.feedback(UiSound::Close, HapticCue::Back);
                    cx.notify();
                }
                _ => {}
            }
            return true;
        }

        if let Some((key, _)) = self.game_menu.clone() {
            let actions = self.game_menu_actions(&key, cx);
            let idx = self.desktop_pad.focused_game_menu().unwrap_or(0);
            match pad {
                Pad::Up => {
                    self.desktop_pad.focus = DesktopFocus::GameMenu(
                        DesktopPadState::step_linear(idx, actions.len().max(1), -1),
                    );
                    self.desktop_pad.show();
                    cx.notify();
                }
                Pad::Down => {
                    self.desktop_pad.focus = DesktopFocus::GameMenu(
                        DesktopPadState::step_linear(idx, actions.len().max(1), 1),
                    );
                    self.desktop_pad.show();
                    cx.notify();
                }
                Pad::A => {
                    if let Some(item) = actions.get(idx) {
                        self.run_game_menu_action(key, item.kind, window, cx);
                        if self.confirm.is_some() {
                            self.desktop_pad.enter_confirm();
                        } else {
                            self.desktop_pad.return_to_grid(self.visible.len());
                        }
                    }
                }
                Pad::B | Pad::X => {
                    self.game_menu = None;
                    self.desktop_pad.return_to_grid(self.visible.len());
                    cx.notify();
                }
                _ => {}
            }
            return true;
        }

        if self.filters_open {
            let count = self.filters_item_count().max(1);
            let idx = self.desktop_pad.focused_filters().unwrap_or(0);
            match pad {
                Pad::Left | Pad::Up => {
                    self.desktop_pad.focus =
                        DesktopFocus::Filters(DesktopPadState::step_linear(idx, count, -1));
                    self.desktop_pad.show();
                    cx.notify();
                }
                Pad::Right | Pad::Down => {
                    self.desktop_pad.focus =
                        DesktopFocus::Filters(DesktopPadState::step_linear(idx, count, 1));
                    self.desktop_pad.show();
                    cx.notify();
                }
                Pad::A => {
                    self.activate_filters_item(idx, cx);
                }
                Pad::B | Pad::X => {
                    self.filters_open = false;
                    self.desktop_pad.return_to_grid(self.visible.len());
                    cx.notify();
                }
                _ => {}
            }
            return true;
        }

        if self.friends_panel.open {
            if pad == Pad::B {
                self.friends_panel.open = false;
                self.friends_panel.status_menu_open = false;
                self.desktop_pad.return_to_grid(self.visible.len());
                cx.notify();
            }
            return true;
        }

        if self.stats_modal.is_some() {
            match pad {
                Pad::Left => {
                    if self
                        .stats_modal
                        .as_mut()
                        .is_some_and(|s| s.step_review_slide(-1))
                    {
                        cx.notify();
                    }
                }
                Pad::Right => {
                    if self
                        .stats_modal
                        .as_mut()
                        .is_some_and(|s| s.step_review_slide(1))
                    {
                        cx.notify();
                    }
                }
                Pad::LB => {
                    if self
                        .stats_modal
                        .as_mut()
                        .is_some_and(|s| s.step_review_slide(-1))
                    {
                        cx.notify();
                    } else {
                        self.cycle_statistics_period(-1, cx);
                    }
                }
                Pad::RB => {
                    if self
                        .stats_modal
                        .as_mut()
                        .is_some_and(|s| s.step_review_slide(1))
                    {
                        cx.notify();
                    } else {
                        self.cycle_statistics_period(1, cx);
                    }
                }
                Pad::LT => {
                    self.step_statistics_period(-1, cx);
                }
                Pad::RT => {
                    self.step_statistics_period(1, cx);
                }
                Pad::Up | Pad::ScrollUp => {
                    self.scroll_statistics(-240., cx);
                }
                Pad::Down | Pad::ScrollDown => {
                    self.scroll_statistics(240., cx);
                }
                Pad::B => {
                    self.dismiss_statistics(cx);
                    self.desktop_pad.return_to_grid(self.visible.len());
                }
                _ => {}
            }
            return true;
        }

        if self.quick_launch.is_some() {
            if pad == Pad::B {
                self.close_quick_launch(window, cx);
                self.desktop_pad.return_to_grid(self.visible.len());
            }
            return true;
        }

        if self.what_to_play.is_some() {
            if pad == Pad::B {
                self.what_to_play = None;
                self.desktop_pad.return_to_grid(self.visible.len());
                cx.notify();
            }
            return true;
        }

        if self.tierlist.is_some() {
            if pad == Pad::B {
                self.dismiss_tierlist_escape(window, cx);
                self.desktop_pad.return_to_grid(self.visible.len());
            }
            return true;
        }

        if let Some(state) = self.game_settings.as_mut() {
            match pad {
                Pad::Up | Pad::ScrollUp => {
                    let off = state.scroll.offset();
                    state
                        .scroll
                        .set_offset(point(off.x, (off.y + px(110.)).min(px(0.))));
                    cx.notify();
                }
                Pad::Down | Pad::ScrollDown => {
                    let off = state.scroll.offset();
                    state.scroll.set_offset(point(off.x, off.y - px(110.)));
                    cx.notify();
                }
                Pad::RB | Pad::RT => {
                    let key = state.game_key.clone();
                    self.close_game_settings(window, cx);
                    self.open_launch_settings(key, cx);
                    self.feedback(UiSound::TabRight, HapticCue::Tab);
                }
                Pad::LB | Pad::LT => {
                    let game = std::sync::Arc::new(state.game.clone());
                    self.close_game_settings(window, cx);
                    self.open_replay_game_settings(game, cx);
                    self.feedback(UiSound::TabLeft, HapticCue::Tab);
                }
                Pad::B => {
                    self.close_game_settings(window, cx);
                    self.desktop_pad.return_to_grid(self.visible.len());
                    self.feedback(UiSound::Close, HapticCue::Back);
                }
                _ => {}
            }
            return true;
        }

        if let Some(state) = self.game_settings_modal.as_mut() {
            match pad {
                Pad::Up | Pad::ScrollUp => {
                    let off = state.scroll.offset();
                    state
                        .scroll
                        .set_offset(point(off.x, (off.y + px(110.)).min(px(0.))));
                    cx.notify();
                }
                Pad::Down | Pad::ScrollDown => {
                    let off = state.scroll.offset();
                    state.scroll.set_offset(point(off.x, off.y - px(110.)));
                    cx.notify();
                }
                Pad::LB | Pad::LT => {
                    let key = state.game.key.clone();
                    self.save_and_close_launch_settings(cx);
                    self.open_game_settings(&key, window, cx);
                    self.feedback(UiSound::TabLeft, HapticCue::Tab);
                }
                Pad::RB | Pad::RT => {
                    let game = std::sync::Arc::new(state.game.clone());
                    self.save_and_close_launch_settings(cx);
                    self.open_replay_game_settings(game, cx);
                    self.feedback(UiSound::TabRight, HapticCue::Tab);
                }
                Pad::B => {
                    self.save_and_close_launch_settings(cx);
                    self.desktop_pad.return_to_grid(self.visible.len());
                    self.feedback(UiSound::Close, HapticCue::Back);
                }
                _ => {}
            }
            return true;
        }

        if let Some(state) = self.proton_modal.as_mut() {
            match pad {
                Pad::Up | Pad::ScrollUp => {
                    let off = state.scroll.offset();
                    state
                        .scroll
                        .set_offset(point(off.x, (off.y + px(110.)).min(px(0.))));
                    cx.notify();
                }
                Pad::Down | Pad::ScrollDown => {
                    let off = state.scroll.offset();
                    state.scroll.set_offset(point(off.x, off.y - px(110.)));
                    cx.notify();
                }
                Pad::B => {
                    self.close_proton_manager(cx);
                    self.desktop_pad.return_to_grid(self.visible.len());
                    self.feedback(UiSound::Close, HapticCue::Back);
                }
                _ => {}
            }
            return true;
        }

        if let Some(state) = self.mangohud_modal.as_mut() {
            match pad {
                Pad::Up | Pad::ScrollUp => {
                    let off = state.scroll.offset();
                    state
                        .scroll
                        .set_offset(point(off.x, (off.y + px(110.)).min(px(0.))));
                    cx.notify();
                }
                Pad::Down | Pad::ScrollDown => {
                    let off = state.scroll.offset();
                    state.scroll.set_offset(point(off.x, off.y - px(110.)));
                    cx.notify();
                }
                Pad::B => {
                    self.close_mangohud_settings(cx);
                    self.desktop_pad.return_to_grid(self.visible.len());
                    self.feedback(UiSound::Close, HapticCue::Back);
                }
                _ => {}
            }
            return true;
        }

        if let Some(game) = self.replay_game_settings.clone() {
            match pad {
                Pad::Up | Pad::ScrollUp => {
                    let off = self.replay_game_settings_scroll.offset();
                    self.replay_game_settings_scroll
                        .set_offset(point(off.x, (off.y + px(110.)).min(px(0.))));
                    cx.notify();
                }
                Pad::Down | Pad::ScrollDown => {
                    let off = self.replay_game_settings_scroll.offset();
                    self.replay_game_settings_scroll
                        .set_offset(point(off.x, off.y - px(110.)));
                    cx.notify();
                }
                Pad::LB | Pad::LT => {
                    self.replay_game_settings = None;
                    self.open_launch_settings(game.key.clone(), cx);
                    self.feedback(UiSound::TabLeft, HapticCue::Tab);
                }
                Pad::RB | Pad::RT => {
                    self.replay_game_settings = None;
                    self.open_game_settings(&game.key, window, cx);
                    self.feedback(UiSound::TabRight, HapticCue::Tab);
                }
                Pad::B => {
                    self.replay_game_settings = None;
                    self.feedback(UiSound::Close, HapticCue::Back);
                    cx.notify();
                }
                _ => {}
            }
            return true;
        }

        if self.overlay_modal_open {
            if pad == Pad::B {
                self.overlay_modal_open = false;
                self.feedback(UiSound::Close, HapticCue::Back);
                cx.notify();
            }
            return true;
        }

        if self.replay_modal_open {
            match pad {
                Pad::Up | Pad::ScrollUp => {
                    let off = self.replay_scroll.offset();
                    self.replay_scroll
                        .set_offset(point(off.x, (off.y + px(110.)).min(px(0.))));
                    cx.notify();
                }
                Pad::Down | Pad::ScrollDown => {
                    let off = self.replay_scroll.offset();
                    self.replay_scroll
                        .set_offset(point(off.x, off.y - px(110.)));
                    cx.notify();
                }
                Pad::B => {
                    self.replay_modal_open = false;
                    self.feedback(UiSound::Close, HapticCue::Back);
                    cx.notify();
                }
                _ => {}
            }
            return true;
        }

        if self.diagnostic_log_open {
            if pad == Pad::B {
                self.diagnostic_log_open = false;
                cx.notify();
            }
            return true;
        }

        if self.saves_modal.is_some() {
            if pad == Pad::B {
                self.saves_modal = None;
                cx.notify();
            }
            return true;
        }

        if self.sync_modal.is_some() {
            if pad == Pad::B {
                self.sync_modal = None;
                cx.notify();
            }
            return true;
        }

        if self.lan_share_modal.is_some() {
            self.on_lan_share_modal_pad(pad, cx);
            return true;
        }

        if let Some(state) = self.storage_modal.as_mut() {
            match pad {
                Pad::Up | Pad::ScrollUp => {
                    let off = state.scroll.offset();
                    state
                        .scroll
                        .set_offset(point(off.x, (off.y + px(110.)).min(px(0.))));
                    cx.notify();
                }
                Pad::Down | Pad::ScrollDown => {
                    let off = state.scroll.offset();
                    state.scroll.set_offset(point(off.x, off.y - px(110.)));
                    cx.notify();
                }
                Pad::B => {
                    self.storage_modal = None;
                    self.feedback(UiSound::Close, HapticCue::Back);
                    cx.notify();
                }
                _ => {}
            }
            return true;
        }

        if self.sideload_modal.is_some() {
            if pad == Pad::B {
                self.sideload_modal = None;
                cx.notify();
            }
            return true;
        }

        false
    }

    pub(crate) fn activate_settings_item(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::settings_ui::SettingsSection;
        match self.settings_section {
            SettingsSection::General => match idx {
                0 => {
                    let backend = self.backend.clone();
                    backend.set_automatic_game_updates(!backend.automatic_game_updates());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    self.check_game_updates(false, cx);
                    cx.notify();
                }
                1 => {
                    let backend = self.backend.clone();
                    backend.set_exit_with_game(!backend.exit_with_game());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    cx.notify();
                }
                2 => self.toggle_close_to_tray(cx),
                3 => self.toggle_start_with_system(cx),
                4 => self.toggle_uri_handlers(cx),
                5 => {
                    let backend = self.backend.clone();
                    backend.set_console_sounds(!backend.console_sounds());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    cx.notify();
                }
                6 => {
                    let backend = self.backend.clone();
                    backend.set_console_haptics(!backend.console_haptics());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    cx.notify();
                }
                7 if self.console_mode => {
                    self.menu = false;
                    self.toggle_console_mode(window, cx);
                }
                _ => {}
            },
            SettingsSection::Performance => {
                let show_anti_lag = self.show_anti_lag_setting();
                let offset = if !show_anti_lag && idx >= 1 { idx + 1 } else { idx };
                match offset {
                    0 => self.update_launch_defaults(|d| d.gamemode = !d.gamemode, cx),
                    1 => self.update_launch_defaults(|d| d.anti_lag = !d.anti_lag, cx),
                    2 => self.update_launch_defaults(|d| d.wayland = !d.wayland, cx),
                    3 => self.update_launch_defaults(|d| d.low_latency = !d.low_latency, cx),
                    4 => self.open_proton_manager(None, cx),
                    5 => self.open_mangohud_settings(None, cx),
                    6 => self.toggle_steam_shader_enabled(cx),
                    7 => self.toggle_steam_shader_background(cx),
                    _ => {}
                }
            }
            SettingsSection::Overlay => match idx {
                0 => self.update_overlay_config(|c| c.enabled = !c.enabled, cx),
                1 => self.open_replay_settings(cx),
                _ => {}
            },
            SettingsSection::Library => match idx {
                0 => {
                    let backend = self.backend.clone();
                    backend.set_always_show_drive_filter(!backend.always_show_drive_filter());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    self.sync_drive_filter_visibility(cx);
                }
                1 => {
                    let backend = self.backend.clone();
                    backend.set_always_show_linux_compatibility(
                        !backend.always_show_linux_compatibility(),
                    );
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    self.sync_linux_compatibility_visibility(cx);
                }
                2 => {
                    let backend = self.backend.clone();
                    backend.set_console_on_connect(!backend.console_on_connect());
                    cx.background_executor()
                        .spawn(async move { backend.save_ui() })
                        .detach();
                    cx.notify();
                }
                3 => {
                    self.open_providers(cx);
                    self.desktop_pad.enter_providers();
                }
                4 => self.open_storage_modal(cx),
                5 => self.open_statistics(cx),
                _ => {}
            },
            SettingsSection::Sync => match idx {
                0 => self.open_sync_modal(cx),
                1 => self.open_lan_share_modal(cx),
                2 if raesir_backend::mods::nexus_account::configured() => {
                    self.trigger_nexus_account_action(cx);
                }
                _ => {}
            },
        }
    }

    pub(crate) fn on_desktop_pad(
        &mut self,
        pad: Pad,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.desktop_pad.show();
        if self.pad_search_open && pad == Pad::B {
            self.close_pad_search(window, cx);
            return;
        }
        let header_list = header_targets(
            &self.header_state.visible_stores,
            self.header_state.show_verification,
            self.header_state.downloads.is_some(),
            self.header_state.filters_open,
            !self.header_state.active_extra_filters().is_empty(),
        );
        let banner_actions = self.banner_actions();

        if !matches!(
            self.desktop_pad.focus,
            DesktopFocus::Grid(_) | DesktopFocus::Header(_) | DesktopFocus::Banner(_)
        ) {
            self.desktop_pad.return_to_grid(self.visible.len());
        }

        match pad {
            Pad::Up | Pad::Down | Pad::Left | Pad::Right => {
                let effective_header_len = if self.console_mode {
                    0
                } else {
                    header_list.len()
                };
                if self.desktop_pad.step_main(
                    pad,
                    self.visible.len(),
                    self.columns,
                    effective_header_len,
                    banner_actions.len(),
                ) {
                    self.feedback(UiSound::Move, HapticCue::Tick);
                    if let DesktopFocus::Grid(vis_pos) = self.desktop_pad.focus {
                        let row = 1 + vis_pos / self.columns.max(1);
                        if row == 1 {
                            self.rows.scroll_to(ListOffset {
                                item_ix: 0,
                                offset_in_item: px(0.),
                            });
                        } else if pad == Pad::Up && row <= self.rows.logical_scroll_top().item_ix + 1
                        {
                            self.rows.scroll_to(ListOffset {
                                item_ix: row - 1,
                                offset_in_item: px(0.),
                            });
                        } else {
                            self.rows.scroll_to_reveal_item(row);
                        }
                        if self.console_mode {
                            self.request_console_focused_hero(cx);
                        }
                        if let Some(&game_idx) = self.visible.get(vis_pos) {
                            self.card_tilt.hover_at(
                                game_idx as u64,
                                0.,
                                -0.2,
                                window,
                                cx,
                                |this| &mut this.card_tilt,
                            );
                        }
                    } else {
                        self.card_tilt.clear();
                        self.rows.scroll_to(ListOffset {
                            item_ix: 0,
                            offset_in_item: px(0.),
                        });
                    }
                    cx.notify();
                } else {
                    self.feedback(UiSound::Boundary, HapticCue::Boundary);
                }
            }
            Pad::ScrollUp => {
                let cur = self.rows.logical_scroll_top().item_ix;
                if cur <= 1 {
                    self.rows.scroll_to(ListOffset {
                        item_ix: 0,
                        offset_in_item: px(0.),
                    });
                } else {
                    self.rows.scroll_to_reveal_item(cur - 1);
                }
                cx.notify();
            }
            Pad::ScrollDown => {
                let cur = self.rows.logical_scroll_top().item_ix;
                let max = self.rows.item_count().saturating_sub(1);
                self.rows.scroll_to_reveal_item((cur + 1).min(max));
                cx.notify();
            }
            Pad::A => {
                match self.desktop_pad.focus {
                    DesktopFocus::Grid(vis_pos) => {
                        if let Some(&game_idx) = self.visible.get(vis_pos)
                            && let Some(game) = self.active_games().get(game_idx)
                        {
                            let key = game.source.key.clone();
                            let primary = self
                                .console_mode
                                .then(|| self.console_primary_action(game))
                                .flatten();
                            if let Some(kind) = primary {
                                self.start_play_hold(key, kind, cx);
                            } else {
                                self.feedback(UiSound::Confirm, HapticCue::Confirm);
                                self.open_details(&key, cx);
                            }
                        }
                    }
                    DesktopFocus::Banner(idx) => {
                        self.feedback(UiSound::Confirm, HapticCue::Confirm);
                        if let Some(action) = banner_actions.get(idx).cloned() {
                            self.run_banner_action(action, cx);
                        }
                    }
                    DesktopFocus::Header(idx) => {
                        self.feedback(UiSound::Confirm, HapticCue::Confirm);
                        if let Some(&target) = header_list.get(idx) {
                            self.activate_header_target(target, window, cx);
                        }
                    }
                    _ => {}
                }
            }
            Pad::X => {
                if self.console_mode {
                    self.feedback(UiSound::Open, HapticCue::Open);
                    self.toggle_filters(cx);
                } else if let DesktopFocus::Grid(vis_pos) = self.desktop_pad.focus
                    && let Some(&game_idx) = self.visible.get(vis_pos)
                    && let Some(game) = self.active_games().get(game_idx)
                {
                    let key = game.source.key.clone();
                    let actions = self.game_menu_actions(&key, cx);
                    if !actions.is_empty() {
                        let center = point(
                            px(self.header_state.viewport * 0.5 - self.zoom * 8.5),
                            px(self.viewport_height * 0.35),
                        );
                        self.game_menu = Some((key, center));
                        self.desktop_pad.enter_game_menu();
                        self.feedback(UiSound::Open, HapticCue::Open);
                        cx.notify();
                    }
                }
            }
            Pad::Y => {
                self.open_pad_search(window, cx);
            }
            Pad::LB | Pad::LT | Pad::RB | Pad::RT => {
                let delta = if matches!(pad, Pad::LB | Pad::LT) {
                    -1
                } else {
                    1
                };
                if self.console_mode {
                    self.step_console_access(delta, cx);
                } else if matches!(pad, Pad::LB | Pad::RB) {
                    let current = ShelfTab::from_filters(self.access, self.status);
                    let next = ShelfTab::step(current, delta);
                    let (access, status) = next.to_filters();
                    self.access = access;
                    self.status = status;
                    if access == 3 {
                        self.os = 0;
                    }
                    self.filter(cx);
                }
            }
            Pad::Start => {
                if self.console_mode {
                    self.deck.menu_open = !self.deck.menu_open;
                    self.deck.menu_focus = 0;
                    self.deck.power_confirm = None;
                    if self.deck.menu_open {
                        self.deck.menu_anim_seq = self.deck.menu_anim_seq.wrapping_add(1);
                        self.feedback(UiSound::Open, HapticCue::Open);
                    } else {
                        self.feedback(UiSound::Close, HapticCue::Back);
                    }
                    cx.notify();
                } else {
                    self.menu = true;
                    self.refresh_steam_shader_settings(cx);
                    self.desktop_pad.enter_settings();
                    self.feedback(UiSound::Open, HapticCue::Open);
                    cx.notify();
                }
            }
            Pad::Select => {
                if self.console_mode {
                    self.toggle_deck_qam(cx);
                } else if self.download_summary().is_some() {
                    self.toggle_downloads(cx);
                    if self.downloads_open {
                        self.desktop_pad.enter_downloads();
                    }
                }
            }
            Pad::B => {
                self.feedback(UiSound::Back, HapticCue::Back);
                if !self.query.is_empty() {
                    self.search.update(cx, |s, cx| s.emplace("", cx));
                } else if !matches!(self.desktop_pad.focus, DesktopFocus::Grid(_)) {
                    self.desktop_pad.return_to_grid(self.visible.len());
                    cx.notify();
                } else if !self.console_mode {
                    self.desktop_pad.hide();
                    cx.notify();
                }
            }
        }
    }

    fn activate_header_target(
        &mut self,
        target: HeaderTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            HeaderTarget::AllStores => {
                self.store = None;
                self.filter(cx);
            }
            HeaderTarget::Store(idx) => {
                self.store = Some(idx);
                self.filter(cx);
            }
            HeaderTarget::Access(i) => {
                self.access = i;
                if i == 3 {
                    self.status = 0;
                    self.os = 0;
                } else if i == 1 && self.store.is_some_and(|s| STORES[s] == "xbox") {
                    self.status = 0;
                }
                self.filter(cx);
            }
            HeaderTarget::Search => {
                self.open_pad_search(window, cx);
            }
            HeaderTarget::Downloads => {
                self.toggle_downloads(cx);
                if self.downloads_open {
                    self.desktop_pad.enter_downloads();
                }
            }
            HeaderTarget::Status(i) => {
                self.status = i;
                self.filter(cx);
            }
            HeaderTarget::AllVerification => {
                self.verification = None;
                self.filter(cx);
            }
            HeaderTarget::Verification(badge) => {
                self.verification = Some(badge);
                self.filter(cx);
            }
            HeaderTarget::Os(i) => {
                self.os = i;
                self.filter(cx);
            }
            HeaderTarget::Filters => self.toggle_filters(cx),
            HeaderTarget::ClearFilters => self.reset_extra_filters(cx),
            HeaderTarget::Friends => self.toggle_friends(cx),
            HeaderTarget::Statistics => {
                if self.stats_modal.is_some() {
                    self.close_statistics(cx);
                } else {
                    self.open_statistics(cx);
                }
            }
            HeaderTarget::Refresh => self.sync(cx),
            HeaderTarget::Settings => {
                self.menu = !self.menu;
                if self.menu {
                    self.refresh_steam_shader_settings(cx);
                    self.desktop_pad.enter_settings();
                }
                cx.notify();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DesktopFocus, DesktopPadState, HeaderTarget, header_targets};
    use crate::gamepad::Pad;

    #[test]
    fn desktop_focus_traverses_grid_banners_and_header() {
        let mut pad = DesktopPadState::default();
        pad.show();
        assert_eq!(pad.focused_grid(), Some(0));
        assert!(pad.step_main(Pad::Right, 10, 4, 8, 2));
        assert_eq!(pad.focused_grid(), Some(1));
        assert!(pad.step_main(Pad::Down, 10, 4, 8, 2));
        assert_eq!(pad.focused_grid(), Some(5));
        assert!(pad.step_main(Pad::Down, 10, 4, 8, 2));
        assert_eq!(pad.focused_grid(), Some(9));
        assert!(pad.step_main(Pad::Up, 10, 4, 8, 2));
        assert_eq!(pad.focused_grid(), Some(5));
        assert!(pad.step_main(Pad::Up, 10, 4, 8, 2));
        assert_eq!(pad.focused_grid(), Some(1));
        assert!(pad.step_main(Pad::Up, 10, 4, 8, 2));
        assert_eq!(pad.focus, DesktopFocus::Banner(0));
        assert!(pad.step_main(Pad::Right, 10, 4, 8, 2));
        assert_eq!(pad.focus, DesktopFocus::Banner(1));
        assert!(pad.step_main(Pad::Up, 10, 4, 8, 2));
        assert_eq!(pad.focus, DesktopFocus::Header(0));
        assert!(pad.step_main(Pad::Left, 10, 4, 8, 2));
        assert_eq!(pad.focus, DesktopFocus::Header(7));
        assert!(pad.step_main(Pad::Down, 10, 4, 8, 2));
        assert_eq!(pad.focus, DesktopFocus::Banner(0));
        assert!(pad.step_main(Pad::Down, 10, 4, 8, 2));
        assert_eq!(pad.focused_grid(), Some(1));
    }

    #[test]
    fn desktop_focus_hides_cleanly_on_mouse_use() {
        let mut pad = DesktopPadState::default();
        assert_eq!(pad.focused_grid(), None);
        pad.show();
        assert_eq!(pad.focused_grid(), Some(0));
        pad.hide();
        assert_eq!(pad.focused_grid(), None);
        assert_eq!(pad.focused_header(), None);
    }

    #[test]
    fn header_targets_include_all_visible_controls() {
        let collapsed = header_targets(&[0, 1], true, true, false, false);
        assert!(collapsed.contains(&HeaderTarget::Filters));
        assert!(!collapsed.contains(&HeaderTarget::ClearFilters));
        assert!(!collapsed.contains(&HeaderTarget::AllStores));
        assert!(collapsed.contains(&HeaderTarget::Search));
        assert!(collapsed.contains(&HeaderTarget::Downloads));
        assert!(collapsed.contains(&HeaderTarget::Refresh));
        assert!(collapsed.contains(&HeaderTarget::Settings));

        let with_active = header_targets(&[0, 1], true, true, false, true);
        let filter_pos = with_active.iter().position(|t| *t == HeaderTarget::Filters).unwrap();
        assert_eq!(with_active[filter_pos + 1], HeaderTarget::ClearFilters);

        let expanded = header_targets(&[0, 1], true, true, true, true);
        assert!(expanded.contains(&HeaderTarget::AllStores));
        assert!(expanded.contains(&HeaderTarget::Store(0)));
        assert!(expanded.contains(&HeaderTarget::Store(1)));
        assert!(expanded.contains(&HeaderTarget::AllVerification));
    }

    #[test]
    fn linear_stepping_and_single_store_header_targets_behave_cleanly() {
        assert_eq!(DesktopPadState::step_linear(0, 5, -1), 4);
        assert_eq!(DesktopPadState::step_linear(4, 5, 1), 0);
        assert_eq!(DesktopPadState::step_linear(0, 0, 1), 0);

        let single_store = header_targets(&[0], true, false, true, false);
        assert!(!single_store.contains(&HeaderTarget::AllStores));
        assert!(!single_store.contains(&HeaderTarget::Downloads));
        assert!(single_store.contains(&HeaderTarget::AllVerification));

        let mut pad = DesktopPadState::default();
        pad.show();
        assert!(pad.step_main(Pad::Up, 0, 4, 6, 0));
        assert_eq!(pad.focused_header(), Some(0));
    }
}
