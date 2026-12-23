use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Os {
    Linux,
    Windows,
    #[default]
    Unknown,
}

impl Os {
    pub fn host() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "linux") {
            Self::Linux
        } else {
            Self::Unknown
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Source {
    pub path: String,
    #[serde(default)]
    pub os: Os,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PathMapping {
    pub original: String,
    pub mounted: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ScanOptions {
    #[serde(default)]
    pub sources: Vec<Source>,
    #[serde(default)]
    pub mappings: Vec<PathMapping>,
    #[serde(default)]
    pub provider_paths: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub data_dir: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Installation {
    pub library: String,
    pub path: String,
    pub os: Os,
    // installed, incomplete, files_missing, unavailable, external
    pub state: String,
    pub last_seen: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Game {
    pub appid: u32,
    pub title: String,
    pub owned: bool,
    #[serde(default)]
    pub is_demo: bool,
    pub installations: Vec<Installation>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Volume {
    pub id: String,
    pub device: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_devices: Vec<String>,
    pub filesystem: String,
    #[serde(default)]
    pub label: Option<String>,
    /// Raw block-device size, summed across detected members for a Btrfs pool.
    #[serde(default)]
    pub size_bytes: Option<u64>,
    pub mountpoints: Vec<String>,
    /// True when the host reports a mount even if it is not visible inside a sandbox.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mounted: bool,
    pub os: Os,
    pub note: String,
}

impl Volume {
    pub fn is_mounted(&self) -> bool {
        self.mounted || !self.mountpoints.is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub host_os: Os,
    pub games: Vec<Game>,
    pub libraries: Vec<Source>,
    pub volumes: Vec<Volume>,
    #[serde(default)]
    pub linux_systems: Vec<LinuxSystem>,
    pub warnings: Vec<String>,
    pub owned_account: Option<String>,
    #[serde(default)]
    pub owned_source: String,
    #[serde(default)]
    pub epic: EpicReport,
    #[serde(default)]
    pub ea: EaReport,
    #[serde(default)]
    pub catalog: Vec<LibraryGame>,
    #[serde(default)]
    pub scanned_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LinuxSystem {
    pub root: String,
    pub xbox_runtime: bool,
    #[serde(default)]
    pub managed_ferestre: bool,
    #[serde(default)]
    pub ferestre_client: bool,
    #[serde(default)]
    pub ferestre_runtime: bool,
    #[serde(default)]
    pub ferestre_library: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibraryGame {
    pub key: String,
    pub store: String,
    pub id: String,
    pub title: String,
    pub in_library: bool,
    /// Available through the Game Pass catalog or a discovered subscription grant.
    #[serde(default)]
    pub game_pass: bool,
    /// Exclude subscription-only entries from the Purchased view.
    #[serde(default)]
    pub game_pass_only: bool,
    #[serde(default)]
    pub is_demo: bool,
    pub installations: Vec<Installation>,
    pub client: String,
    #[serde(default)]
    pub client_os: Vec<Os>,
    /// Microsoft Store metadata confirms this edition only has console packages.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub xbox_console_only: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ferestre_unsupported_package: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ferestre_pc_package: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ferestre_test: Option<FerestreTest>,
    pub cover: Option<String>,
    pub launch: Option<GameAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<GameAction>,
    #[serde(default)]
    pub install: Option<GameAction>,
    pub store_page: Option<GameAction>,
    pub uninstall: Option<GameAction>,
    #[serde(default)]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_game: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mods: Option<crate::mods::Summary>,
    /// Mods installed in the game folder need a script extender, DLL overrides
    /// or launch switches that Play does not provide.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub modded_launch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_play_history: Option<SteamPlayHistory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_steam_appid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_launchbox_url: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamPlayHistory {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes_played: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FerestreState {
    Playable,
    PlayableWithIssues,
    Menus,
    Broken,
    Untested,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FerestreTest {
    pub state: FerestreState,
    pub last_verified: Option<String>,
    pub summary: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GameAction {
    pub client: String,
    pub target: ActionTarget,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActionTarget {
    Steam {
        root: String,
        appid: u32,
        operation: crate::steam_control::Operation,
    },
    Url {
        url: String,
    },
    Command {
        program: String,
        args: Vec<String>,
        #[serde(default)]
        env: std::collections::BTreeMap<String, String>,
        #[serde(default)]
        cwd: Option<String>,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EaReport {
    pub games: Vec<EaGame>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EaGame {
    pub id: String,
    pub aliases: Vec<String>,
    pub title: String,
    pub library_sources: Vec<String>,
    pub installations: Vec<Installation>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EpicReport {
    pub games: Vec<EpicGame>,
    pub sources: Vec<EpicSource>,
    pub legendary_available: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EpicSource {
    pub path: String,
    // legendary, heroic_cache, heroic_external, egl_manifests, egl_dat, legendary_export
    pub kind: String,
    pub os: Os,
    pub local: bool,
    /// A Wine drive_c or mounted Windows root for translating C: paths.
    #[serde(default)]
    pub drive_c: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EpicGame {
    /// Epic's opaque AppName; never merge on title or with Steam AppIDs.
    pub app_name: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_app: Option<String>,
    pub library_sources: Vec<String>,
    pub installations: Vec<Installation>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EpicOnlineLibrary {
    pub profile: String,
    pub checked_at: u64,
    pub games: Vec<EpicTitle>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EpicTitle {
    pub app_name: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct OwnedLibrary {
    pub steamid: String,
    pub games: Vec<OwnedGame>,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OwnedGame {
    pub appid: u32,
    pub name: String,
    #[serde(default)]
    pub is_demo: bool,
}
