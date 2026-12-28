pub mod deck_mode;
pub mod feedback;
pub mod glyphs;
pub mod osk;

use crate::{
    Launcher, STORES,
    backend::{PartitionChoice, rememberable_partition},
    library::FerestreSetup,
};
use gpui::Context;
use raesir_backend::model::Os;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShelfTab {
    All,
    Installed,
    Owned,
    Subscriptions,
    Store,
}

impl ShelfTab {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Installed,
        Self::Owned,
        Self::Subscriptions,
        Self::Store,
    ];

    pub fn from_filters(access: u8, status: u8) -> Option<Self> {
        match (access, status) {
            (3, _) => Some(Self::Store),
            (_, 1) => Some(Self::Installed),
            (0, 0) => Some(Self::All),
            (1, 0) => Some(Self::Owned),
            (2, _) => Some(Self::Subscriptions),
            _ => None,
        }
    }

    pub fn to_filters(self) -> (u8, u8) {
        match self {
            Self::All => (0, 0),
            Self::Installed => (0, 1),
            Self::Owned => (1, 0),
            Self::Subscriptions => (2, 0),
            Self::Store => (3, 0),
        }
    }

    pub fn step(current: Option<Self>, delta: isize) -> Self {
        let len = Self::ALL.len() as isize;
        let idx = current
            .and_then(|tab| Self::ALL.iter().position(|&t| t == tab))
            .unwrap_or(0) as isize;
        let next = (idx + delta).rem_euclid(len) as usize;
        Self::ALL[next]
    }
}

#[derive(Clone, Debug)]
pub enum BannerActionKind {
    EpicV2SignIn,
    EpicV2Install,
    Ferestre(FerestreSetup),
    SupportProject(&'static str),
    RememberPartition(String),
    DismissPartition(String),
    MountPartition(String),
}

impl Launcher {
    pub(crate) fn banner_actions(&self) -> Vec<BannerActionKind> {
        let mut actions = Vec::new();
        let scope = self.library_scope();
        let store = self.store.map(|s| STORES[s]);
        let runtime_progress = self
            .download_operations
            .get(raesir_backend::ferestre::RUNTIME_JOB);

        if store == Some("epic_v2")
            && scope != 2
            && let Some(status) = self
                .backend
                .provider_statuses()
                .into_iter()
                .find(|s| s.id == raesir_backend::providers::ProviderId::EpicV2)
        {
            let busy = self
                .provider_task
                .as_ref()
                .is_some_and(|(id, _, _)| *id == raesir_backend::providers::ProviderId::EpicV2);
            if !busy {
                if !status.detected && status.managed_installable {
                    actions.push(BannerActionKind::EpicV2Install);
                } else if status.detected && status.signed_in == Some(false) {
                    actions.push(BannerActionKind::EpicV2SignIn);
                }
            }
        }

        let mut ferestre_setup = self
            .report
            .as_ref()
            .and_then(|report| crate::library::ferestre_setup(report, scope, store));
        if self.host == Os::Linux && store == Some("xbox") && scope != 2 {
            if let Some((action, _)) = &self.ferestre_task
                && action.changes_cli()
            {
                ferestre_setup = Some(*action);
            } else if self
                .ferestre_task
                .as_ref()
                .is_some_and(|(action, _)| *action == FerestreSetup::MaintainRuntime)
                || runtime_progress.is_some_and(|state| {
                    state.operation == raesir_backend::steam_control::Operation::Update
                        && (state.active()
                            || state.phase == raesir_backend::steam_control::Phase::Failed)
                })
            {
                ferestre_setup = Some(FerestreSetup::MaintainRuntime);
            }
        }
        let xbox_link_needed = self.report.as_ref().is_some_and(|report| {
            report.linux_systems.iter().any(|system| {
                system.root == "/"
                    && (system.managed_ferestre || system.ferestre_client)
                    && !system.ferestre_library
            })
        });
        if let Some(setup) = ferestre_setup {
            let busy = self.ferestre_task.is_some();
            let runtime_setup = matches!(
                setup,
                FerestreSetup::Runtime | FerestreSetup::MaintainRuntime
            );
            let runtime_active =
                runtime_setup && runtime_progress.is_some_and(|state| state.active());
            if !busy && !runtime_active {
                actions.push(BannerActionKind::Ferestre(setup));
            }
            if runtime_setup && xbox_link_needed && !busy {
                actions.push(BannerActionKind::Ferestre(FerestreSetup::SignIn));
            }
            if setup == FerestreSetup::Install && !busy {
                actions.push(BannerActionKind::SupportProject("nexus"));
            }
        }

        let xbox_notice = ferestre_setup != Some(FerestreSetup::Install)
            && self
                .report
                .as_ref()
                .is_some_and(|report| crate::library::xbox_runtime_notice(report, scope, store));
        if xbox_notice {
            actions.push(BannerActionKind::SupportProject("ferestre"));
            actions.push(BannerActionKind::SupportProject("nexus"));
        }

        let partition_choices = self.backend.partition_choices();
        let mount_failures = self.backend.partition_mount_failures();
        if self.host == Os::Linux
            && !self.syncing
            && !self.closing
            && let Some(report) = &self.report
        {
            for volume in report.volumes.iter().filter(|v| {
                !v.is_mounted()
                    && v.size_bytes.is_none_or(|b| b >= 1024 * 1024 * 1024)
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
            }) {
                let can_mount =
                    raesir_backend::mount::mount_options(&volume.filesystem).is_some();
                if rememberable_partition(&volume.id) {
                    actions.push(BannerActionKind::RememberPartition(volume.id.clone()));
                }
                actions.push(BannerActionKind::DismissPartition(volume.id.clone()));
                if can_mount {
                    actions.push(BannerActionKind::MountPartition(volume.id.clone()));
                }
            }
        }
        actions
    }

    pub(crate) fn run_banner_action(&mut self, action: BannerActionKind, cx: &mut Context<Self>) {
        match action {
            BannerActionKind::EpicV2SignIn => self.sign_in_epic_v2(None, cx),
            BannerActionKind::EpicV2Install => {
                self.install_provider(raesir_backend::providers::ProviderId::EpicV2, cx)
            }
            BannerActionKind::Ferestre(setup) => self.configure_ferestre(setup, cx),
            BannerActionKind::SupportProject(proj) => self.support_project(proj, cx),
            BannerActionKind::RememberPartition(id) => {
                let checked = self.remember_partition(&id);
                self.remember_partitions.insert(id, !checked);
                cx.notify();
            }
            BannerActionKind::DismissPartition(id) => self.ignore_partition(id, cx),
            BannerActionKind::MountPartition(id) => self.mount(id, cx),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ShelfTab;

    #[test]
    fn shelf_tabs_cycle_and_round_trip_filters() {
        assert_eq!(ShelfTab::step(Some(ShelfTab::All), 1), ShelfTab::Installed);
        assert_eq!(ShelfTab::step(Some(ShelfTab::All), -1), ShelfTab::Store);
        assert_eq!(ShelfTab::step(Some(ShelfTab::Store), 1), ShelfTab::All);
        for tab in ShelfTab::ALL {
            let (access, status) = tab.to_filters();
            assert_eq!(ShelfTab::from_filters(access, status), Some(tab));
        }
        assert_eq!(ShelfTab::from_filters(1, 1), Some(ShelfTab::Installed));
        assert_eq!(ShelfTab::from_filters(0, 2), None);
    }
}
