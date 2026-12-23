use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::BTreeMap;

pub const FORMAT: u32 = 1;
pub const STATE_FILE: &str = "state.json";
pub const DEVICES_DIR: &str = "devices";
pub const TAG_PREFIX: &str = "tag:";
pub const DEFAULT_TIERLIST_ID: &str = "played";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomTierlist {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub played_only: bool,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub entries: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub os: String,
    #[serde(default)]
    pub app_version: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stamp {
    pub clock: u64,
    pub at: String,
    pub device: String,
}

impl Ord for Stamp {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.clock, &self.at, &self.device).cmp(&(other.clock, &other.at, &other.device))
    }
}

impl PartialOrd for Stamp {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stamped {
    pub value: Value,
    #[serde(flatten)]
    pub stamp: Stamp,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaySession {
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<String>,
    pub duration_seconds: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Playtime {
    pub minutes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_played: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lowered: Option<Stamp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Field {
    Status,
    Favourite,
    Hidden,
    Rating,
    Notes,
    Tier,
}

impl Field {
    pub const ALL: [Field; 6] = [
        Field::Status,
        Field::Favourite,
        Field::Hidden,
        Field::Rating,
        Field::Notes,
        Field::Tier,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Field::Status => "status",
            Field::Favourite => "favourite",
            Field::Hidden => "hidden",
            Field::Rating => "rating",
            Field::Notes => "notes",
            Field::Tier => "tier",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.key() == key)
    }
}

pub fn tag_of(key: &str) -> Option<&str> {
    key.strip_prefix(TAG_PREFIX).filter(|s| !s.is_empty())
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameState {
    pub store: String,
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Stamped>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playtime: Option<Playtime>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<PlaySession>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceFile {
    pub format: u32,
    pub device: DeviceInfo,
    pub written_at: String,
    #[serde(default)]
    pub clock: u64,
    #[serde(default)]
    pub games: BTreeMap<String, GameState>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tierlists: BTreeMap<String, Stamped>,
}

impl DeviceFile {
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let file: Self = serde_json::from_slice(bytes).ok()?;
        (file.format <= FORMAT && !file.device.id.is_empty()).then_some(file)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(clock: u64, at: &str, device: &str) -> Stamp {
        Stamp {
            clock,
            at: at.into(),
            device: device.into(),
        }
    }

    #[test]
    fn lamport_clock_orders_before_wall_time_and_device_breaks_ties() {
        let windows_skewed = stamp(4, "2026-12-08T23:00:00.000Z", "win");
        let linux_causal = stamp(5, "2026-12-08T19:00:00.000Z", "lin");
        assert!(linux_causal > windows_skewed);
        assert!(stamp(5, "2026-12-08T19:00:01.000Z", "lin") > linux_causal);
        assert!(stamp(5, "2026-12-08T19:00:00.000Z", "z") > linux_causal);
    }

    #[test]
    fn device_file_rejects_future_format_and_truncated_json() {
        let mut f = DeviceFile {
            format: FORMAT,
            device: DeviceInfo {
                id: "dev-1".into(),
                name: "Deck".into(),
                os: "linux".into(),
                app_version: "0.2.0".into(),
            },
            written_at: "2026-12-08T00:00:00Z".into(),
            clock: 2,
            games: BTreeMap::new(),
            tierlists: BTreeMap::new(),
        };
        assert!(DeviceFile::parse(&f.to_bytes()).is_some());
        f.format = FORMAT + 1;
        assert!(DeviceFile::parse(&f.to_bytes()).is_none());
        assert!(DeviceFile::parse(b"{\"format\":1,\"device\":").is_none());
    }
}
