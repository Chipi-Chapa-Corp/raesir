use crate::{
    catalog, discovery, epic_online, epic_v2, ferestre, gog,
    model::{Os, Report},
    platform,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    Steam,
    Epic,
    EpicV2,
    Gog,
    Ea,
    Ubisoft,
    Xbox,
    Wargaming,
    Sideload,
    Emulated,
}

impl ProviderId {
    pub const ALL: [Self; 10] = [
        Self::Steam,
        Self::Epic,
        Self::EpicV2,
        Self::Gog,
        Self::Ea,
        Self::Ubisoft,
        Self::Xbox,
        Self::Wargaming,
        Self::Sideload,
        Self::Emulated,
    ];

    pub const fn is_local_collection(self) -> bool {
        matches!(self, Self::Sideload | Self::Emulated)
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::Steam => "steam",
            Self::Epic => "epic",
            Self::EpicV2 => "epic_v2",
            Self::Gog => "gog",
            Self::Ea => "ea",
            Self::Ubisoft => "ubisoft",
            Self::Xbox => "xbox",
            Self::Wargaming => "wargaming",
            Self::Sideload => "sideload",
            Self::Emulated => "emulated",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Steam => "Steam",
            Self::Epic => "Epic Games",
            Self::EpicV2 => "Epic Games v2",
            Self::Gog => "GOG",
            Self::Ea => "EA",
            Self::Ubisoft => "Ubisoft Connect",
            Self::Xbox => "Xbox",
            Self::Wargaming => "Wargaming",
            Self::Sideload => "Sideloaded",
            Self::Emulated => "Emulated",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|provider| provider.id() == id)
    }

    pub fn install_url(self) -> &'static str {
        match self {
            Self::Steam => "https://store.steampowered.com/about/",
            Self::Epic => {
                if cfg!(windows) {
                    "https://store.epicgames.com/download"
                } else {
                    "https://heroicgameslauncher.com/downloads"
                }
            }
            Self::EpicV2 => "https://launcher.epicgames.com/",
            Self::Gog => "https://www.gog.com/galaxy",
            Self::Ea => "https://www.ea.com/ea-app",
            Self::Ubisoft => "https://www.ubisoft.com/ubisoft-connect/download",
            Self::Xbox => "https://www.xbox.com/apps/xbox-app-on-pc",
            Self::Wargaming => "https://wargaming.net/en/wgc",
            Self::Sideload | Self::Emulated => "",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderPreference {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderStatus {
    pub id: ProviderId,
    pub visible: bool,
    pub detected: bool,
    pub detected_path: Option<String>,
    pub custom_path: Option<String>,
    pub managed_installed: bool,
    pub managed_installable: bool,
    pub signed_in: Option<bool>,
}

fn existing_custom(pref: Option<&ProviderPreference>) -> Option<PathBuf> {
    pref.and_then(|p| p.path.as_deref())
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.exists())
}

fn first_local_install_path(report: &Report, store: &str) -> Option<String> {
    report
        .catalog
        .iter()
        .filter(|g| g.store == store)
        .find_map(|g| {
            g.installations
                .iter()
                .find(|i| catalog::local(std::slice::from_ref(i)))
                .map(|i| i.library.clone())
        })
}

pub fn inspect(
    report: Option<&Report>,
    prefs: &HashMap<ProviderId, ProviderPreference>,
) -> Vec<ProviderStatus> {
    inspect_with_data(report, prefs, None)
}

pub fn inspect_with_data(
    report: Option<&Report>,
    prefs: &HashMap<ProviderId, ProviderPreference>,
    data_dir: Option<&Path>,
) -> Vec<ProviderStatus> {
    let home = platform::home();
    ProviderId::ALL
        .into_iter()
        .map(|id| {
            let pref = prefs.get(&id);
            let custom_path = pref
                .and_then(|p| p.path.clone())
                .filter(|p| !p.trim().is_empty());
            let valid_custom = existing_custom(pref);

            let valid_custom_str = valid_custom
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned());

            let (detected_path, managed_installed, managed_installable) = match id {
                ProviderId::Steam => {
                    let path = valid_custom_str
                        .or_else(|| {
                            report.and_then(|r| {
                                r.libraries
                                    .iter()
                                    .find(|s| s.os == Os::host())
                                    .map(|s| s.path.clone())
                            })
                        })
                        .or_else(|| discovery::program("steam"))
                        .or_else(|| {
                            home.as_ref()
                                .map(|h| h.join(".var/app/com.valvesoftware.Steam"))
                                .filter(|p| p.is_dir())
                                .map(|p| p.to_string_lossy().into_owned())
                        });
                    (path, false, false)
                }
                ProviderId::Epic => {
                    let path = valid_custom_str
                        .or_else(|| {
                            report.and_then(|r| {
                                r.epic
                                    .sources
                                    .iter()
                                    .find(|s| s.local)
                                    .map(|s| s.path.clone())
                            })
                        })
                        .or_else(|| {
                            epic_online::binary().map(|p| p.to_string_lossy().into_owned())
                        })
                        .or_else(|| {
                            home.as_ref()
                                .map(|h| h.join(".var/app/com.heroicgameslauncher.hgl"))
                                .filter(|p| p.is_dir())
                                .map(|p| p.to_string_lossy().into_owned())
                        });
                    (path, false, false)
                }
                ProviderId::EpicV2 => {
                    let managed = epic_v2::managed_installed();
                    let launcher = epic_v2::discover_launcher(valid_custom.as_deref());
                    let path = launcher
                        .as_ref()
                        .map(epic_v2::LauncherInstall::display_path)
                        .or(valid_custom_str);
                    (path, managed, epic_v2::managed_install_supported())
                }
                ProviderId::Gog => {
                    let managed = data_dir.is_some_and(gog::managed_installed);
                    let path = valid_custom_str
                        .or_else(|| {
                            data_dir
                                .and_then(|d| gog::find_gogdl(d, valid_custom.as_deref()))
                                .map(|p| p.to_string_lossy().into_owned())
                        })
                        .or_else(|| report.and_then(|r| first_local_install_path(r, "gog")))
                        .or_else(|| {
                            report
                                .filter(|r| r.catalog.iter().any(|g| g.store == "gog"))
                                .map(|_| "GOG".into())
                        });
                    (path, managed, gog::managed_install_supported())
                }
                ProviderId::Ea => {
                    let path = valid_custom_str
                        .or_else(|| report.and_then(|r| first_local_install_path(r, "ea")))
                        .or_else(|| {
                            report
                                .filter(|r| !r.ea.games.is_empty())
                                .map(|_| "EA app".into())
                        });
                    (path, false, false)
                }
                ProviderId::Ubisoft => {
                    let path = valid_custom_str
                        .or_else(|| report.and_then(|r| first_local_install_path(r, "ubisoft")))
                        .or_else(|| {
                            report
                                .filter(|r| {
                                    r.catalog
                                        .iter()
                                        .any(|g| g.store == "ubisoft" && g.client_os.contains(&Os::host()))
                                })
                                .map(|_| "Ubisoft Connect".into())
                        });
                    (path, false, false)
                }
                ProviderId::Xbox => {
                    let managed = ferestre::managed_installed();
                    let path = valid_custom_str
                        .or_else(|| ferestre::Client::discover().map(|c| c.program))
                        .or_else(|| {
                            (Os::host() == Os::Windows)
                                .then(|| "Xbox App".into())
                        });
                    (path, managed, ferestre::setup_supported())
                }
                ProviderId::Wargaming => {
                    let path = valid_custom_str
                        .or_else(|| report.and_then(|r| first_local_install_path(r, "wargaming")))
                        .or_else(|| {
                            report
                                .filter(|r| {
                                    r.catalog.iter().any(|g| {
                                        g.store == "wargaming" && g.client_os.contains(&Os::host())
                                    })
                                })
                                .map(|_| "Wargaming Game Center".into())
                        });
                    (path, false, false)
                }
                ProviderId::Sideload => {
                    let count = report
                        .map(|r| r.catalog.iter().filter(|g| g.store == "sideload").count())
                        .unwrap_or(0);
                    let path = (count > 0).then(|| {
                        if count == 1 {
                            "1 sideloaded game".into()
                        } else {
                            format!("{count} sideloaded games")
                        }
                    });
                    (path, false, false)
                }
                ProviderId::Emulated => {
                    let count = report
                        .map(|r| r.catalog.iter().filter(|g| g.store == "emulated").count())
                        .unwrap_or(0);
                    let path = (count > 0).then(|| {
                        if count == 1 {
                            "1 emulated game".into()
                        } else {
                            format!("{count} emulated games")
                        }
                    });
                    (path, false, false)
                }
            };

            let signed_in = match id {
                ProviderId::EpicV2 => Some(epic_v2::has_account(valid_custom.as_deref())),
                ProviderId::Gog => Some(data_dir.is_some_and(gog::is_logged_in)),
                ProviderId::Xbox => report.map(|r| {
                    r.linux_systems
                        .iter()
                        .any(|s| s.root == "/" && s.ferestre_library)
                }),
                _ => None,
            };

            let detected = detected_path.is_some();
            let visible = pref.and_then(|p| p.visible).unwrap_or(detected);

            ProviderStatus {
                id,
                visible,
                detected,
                detected_path,
                custom_path,
                managed_installed,
                managed_installable,
                signed_in,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_ids_and_custom_path_override_round_trip() {
        for id in ProviderId::ALL {
            assert_eq!(ProviderId::from_id(id.id()), Some(id));
        }
        let dir = tempfile::tempdir().unwrap();
        let custom = dir.path().to_string_lossy().into_owned();
        let prefs = HashMap::from([(
            ProviderId::Ea,
            ProviderPreference {
                visible: Some(false),
                path: Some(custom.clone()),
            },
        )]);
        let statuses = inspect(None, &prefs);
        let ea = statuses.iter().find(|s| s.id == ProviderId::Ea).unwrap();
        assert!(!ea.visible);
        assert!(ea.detected);
        assert_eq!(ea.detected_path.as_deref(), Some(custom.as_str()));
        assert_eq!(ea.custom_path.as_deref(), Some(custom.as_str()));

        let ubisoft = statuses.iter().find(|s| s.id == ProviderId::Ubisoft).unwrap();
        assert!(!ubisoft.detected);
        assert!(!ubisoft.visible);

        let epic_v2 = statuses.iter().find(|s| s.id == ProviderId::EpicV2).unwrap();
        assert_eq!(epic_v2.visible, epic_v2.detected);
        assert_eq!(
            epic_v2.managed_installable,
            epic_v2::managed_install_supported()
        );
    }
}
