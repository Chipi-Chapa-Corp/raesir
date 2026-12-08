use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProtonSource {
    GeProton,
    ProtonCachyos,
    UmuProton,
    DwProton,
    ProtonEm,
    ProtonSarek,
}

struct RepoSpec {
    source: ProtonSource,
    label: &'static str,
    github: &'static str,
    archives: &'static [&'static str],
    x86_64: Option<&'static str>,
    arm64: Option<&'static str>,
    skip: &'static [&'static str],
    description: &'static str,
}

const TAR_GZ: &[&str] = &[".tar.gz"];
const TAR_XZ: &[&str] = &[".tar.xz"];

const SPECS: [RepoSpec; 6] = [
    RepoSpec {
        source: ProtonSource::GeProton,
        label: "GE-Proton",
        github: "GloriousEggroll/proton-ge-custom",
        archives: TAR_GZ,
        x86_64: None,
        arm64: Some("-aarch64"),
        skip: &[],
        description: "Community Proton with media codecs & protonfixes",
    },
    RepoSpec {
        source: ProtonSource::ProtonCachyos,
        label: "Proton-CachyOS",
        github: "CachyOS/proton-cachyos",
        archives: TAR_XZ,
        x86_64: Some("-x86_64.tar"),
        arm64: Some("-arm64.tar"),
        skip: &[],
        description: "Performance-tuned Proton with DLSS/FSR4/Reflex flags",
    },
    RepoSpec {
        source: ProtonSource::UmuProton,
        label: "UMU-Proton",
        github: "Open-Wine-Components/umu-proton",
        archives: TAR_GZ,
        x86_64: None,
        arm64: None,
        skip: &[],
        description: "Official Proton build for umu-launcher",
    },
    RepoSpec {
        source: ProtonSource::DwProton,
        label: "DW-Proton",
        github: "dawn-winery/dwproton-mirror",
        archives: TAR_XZ,
        x86_64: Some("-x86_64.tar"),
        arm64: None,
        skip: &[],
        description: "Dawn Winery bleeding-edge Proton builds",
    },
    RepoSpec {
        source: ProtonSource::ProtonEm,
        label: "Proton-EM",
        github: "BananaWorks07/Proton",
        archives: TAR_XZ,
        x86_64: None,
        arm64: None,
        skip: &[],
        description: "Extended Proton with extra game patches",
    },
    RepoSpec {
        source: ProtonSource::ProtonSarek,
        label: "Proton-Sarek",
        github: "pythonlover02/Proton-Sarek",
        archives: TAR_GZ,
        x86_64: None,
        arm64: None,
        skip: &["-async"],
        description: "Proton targeting older Vulkan 1.1/1.2 GPUs",
    },
];

impl ProtonSource {
    pub const ALL: [Self; 6] = [
        Self::GeProton,
        Self::ProtonCachyos,
        Self::UmuProton,
        Self::DwProton,
        Self::ProtonEm,
        Self::ProtonSarek,
    ];

    fn spec(self) -> &'static RepoSpec {
        SPECS
            .iter()
            .find(|s| s.source == self)
            .expect("all ProtonSource variants have a spec")
    }

    pub fn offered() -> Vec<Self> {
        let arm = cfg!(target_arch = "aarch64");
        Self::ALL
            .into_iter()
            .filter(|s| !arm || s.spec().arm64.is_some())
            .collect()
    }

    pub fn label(self) -> &'static str {
        self.spec().label
    }

    pub fn description(self) -> &'static str {
        self.spec().description
    }

    pub fn github(self) -> &'static str {
        self.spec().github
    }

    pub fn api_url(self) -> String {
        format!(
            "https://api.github.com/repos/{}/releases?per_page=20",
            self.github()
        )
    }

    pub fn latest_version_name(self) -> String {
        format!("{}-latest", self.label())
    }

    pub fn from_label(label: &str) -> Option<Self> {
        SPECS
            .iter()
            .find(|s| s.label.eq_ignore_ascii_case(label.trim()))
            .map(|s| s.source)
    }

    pub fn parse_releases(self, json: &str) -> Result<Vec<ProtonRelease>, String> {
        parse_releases_for_arch(self, json, cfg!(target_arch = "aarch64"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtonRelease {
    pub version: String,
    pub source: ProtonSource,
    pub tag: String,
    pub date: String,
    pub download_url: String,
    pub size_bytes: u64,
    pub checksum_url: Option<String>,
    pub release_url: String,
    pub is_latest_channel: bool,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    #[serde(default)]
    size: u64,
    browser_download_url: String,
}

pub fn is_safe_build_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '\0'])
        && name.len() <= 160
}

pub fn parse_releases_for_arch(
    source: ProtonSource,
    json: &str,
    arm64: bool,
) -> Result<Vec<ProtonRelease>, String> {
    let spec = source.spec();
    let releases: Vec<GhRelease> =
        serde_json::from_str(json).map_err(|e| format!("Invalid GitHub releases JSON: {e}"))?;
    let mut parsed = Vec::new();
    for rel in releases {
        if rel.draft || rel.prerelease || !is_safe_build_name(&rel.tag_name) {
            continue;
        }
        let archive = rel.assets.iter().find(|asset| {
            if !spec.archives.iter().any(|ext| asset.name.ends_with(ext)) {
                return false;
            }
            if spec.skip.iter().any(|skip| asset.name.contains(skip)) {
                return false;
            }
            if arm64 {
                spec.arm64.is_some_and(|needle| asset.name.contains(needle))
            } else {
                if let Some(arm_needle) = spec.arm64
                    && asset.name.contains(arm_needle)
                {
                    return false;
                }
                match spec.x86_64 {
                    Some(needle) => asset.name.contains(needle),
                    None => !asset.name.contains("aarch64") && !asset.name.contains("arm64"),
                }
            }
        });
        let Some(archive) = archive else {
            continue;
        };
        let checksum_url = rel
            .assets
            .iter()
            .find(|asset| {
                asset.name.ends_with(".sha512sum")
                    || asset.name.ends_with(".sha256sum")
                    || asset.name == format!("{}.sha512", archive.name)
                    || asset.name == format!("{}.sha256", archive.name)
            })
            .map(|asset| asset.browser_download_url.clone());
        let date = rel
            .published_at
            .split('T')
            .next()
            .unwrap_or("")
            .to_owned();
        parsed.push(ProtonRelease {
            version: rel.tag_name.clone(),
            source,
            tag: rel.tag_name,
            date,
            download_url: archive.browser_download_url.clone(),
            size_bytes: archive.size,
            checksum_url,
            release_url: rel.html_url,
            is_latest_channel: false,
        });
    }

    if let Some(newest) = parsed.first().cloned() {
        let latest = ProtonRelease {
            version: source.latest_version_name(),
            is_latest_channel: true,
            ..newest
        };
        parsed.insert(0, latest);
    }

    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ge_proton_releases_and_synthesizes_latest_channel() {
        let json = r#"[
            {
                "tag_name": "GE-Proton10-4",
                "published_at": "2026-10-12T18:00:00Z",
                "html_url": "https://github.com/GloriousEggroll/proton-ge-custom/releases/tag/GE-Proton10-4",
                "assets": [
                    {"name": "GE-Proton10-4.tar.gz", "size": 450000000, "browser_download_url": "https://example.invalid/GE-Proton10-4.tar.gz"},
                    {"name": "GE-Proton10-4.sha512sum", "size": 140, "browser_download_url": "https://example.invalid/GE-Proton10-4.sha512sum"}
                ]
            },
            {
                "tag_name": "GE-Proton10-3",
                "published_at": "2026-09-01T10:00:00Z",
                "html_url": "https://github.com/GloriousEggroll/proton-ge-custom/releases/tag/GE-Proton10-3",
                "assets": [
                    {"name": "GE-Proton10-3-aarch64.tar.gz", "size": 420000000, "browser_download_url": "https://example.invalid/arm.tar.gz"},
                    {"name": "GE-Proton10-3.tar.gz", "size": 440000000, "browser_download_url": "https://example.invalid/x64.tar.gz"}
                ]
            }
        ]"#;

        let list = parse_releases_for_arch(ProtonSource::GeProton, json, false).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].version, "GE-Proton-latest");
        assert!(list[0].is_latest_channel);
        assert_eq!(list[0].tag, "GE-Proton10-4");
        assert_eq!(
            list[0].checksum_url.as_deref(),
            Some("https://example.invalid/GE-Proton10-4.sha512sum")
        );
        assert_eq!(list[1].version, "GE-Proton10-4");
        assert_eq!(list[2].download_url, "https://example.invalid/x64.tar.gz");

        let arm_list = parse_releases_for_arch(ProtonSource::GeProton, json, true).unwrap();
        assert_eq!(arm_list.len(), 2);
        assert_eq!(arm_list[0].version, "GE-Proton-latest");
        assert_eq!(arm_list[0].tag, "GE-Proton10-3");
        assert_eq!(arm_list[0].download_url, "https://example.invalid/arm.tar.gz");
    }

    #[test]
    fn filters_cachyos_x86_64_and_skips_sarek_async() {
        let cachy = r#"[{
            "tag_name": "cachyos-10.0-20261001-slr",
            "published_at": "2026-10-01T00:00:00Z",
            "assets": [
                {"name": "proton-cachyos-10.0-x86_64_v3.tar.xz", "size": 100, "browser_download_url": "https://example.invalid/v3.tar.xz"},
                {"name": "proton-cachyos-10.0-x86_64.tar.xz", "size": 100, "browser_download_url": "https://example.invalid/x64.tar.xz"}
            ]
        }]"#;
        let list = parse_releases_for_arch(ProtonSource::ProtonCachyos, cachy, false).unwrap();
        assert_eq!(list[0].version, "Proton-CachyOS-latest");
        assert_eq!(list[0].download_url, "https://example.invalid/x64.tar.xz");

        let sarek = r#"[{
            "tag_name": "Sarek10-1",
            "published_at": "2026-10-01T00:00:00Z",
            "assets": [
                {"name": "Proton-Sarek10-1-async.tar.gz", "size": 100, "browser_download_url": "https://example.invalid/async.tar.gz"},
                {"name": "Proton-Sarek10-1.tar.gz", "size": 100, "browser_download_url": "https://example.invalid/normal.tar.gz"}
            ]
        }]"#;
        let list = parse_releases_for_arch(ProtonSource::ProtonSarek, sarek, false).unwrap();
        assert_eq!(list[1].download_url, "https://example.invalid/normal.tar.gz");
    }
}
