use super::config::{ReplayCodec, ReplayEncoder};

pub const MIN_GSR_VERSION: (u32, u32, u32) = (6, 0, 0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    pub name: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HardwareInfo {
    pub version: Option<(u32, u32, u32)>,
    pub display_server: String,
    pub vendor: String,
    pub app_audio: bool,
    pub codecs: Vec<String>,
    pub containers: Vec<String>,
    pub screens: Vec<Screen>,
}

impl HardwareInfo {
    pub fn parse_gsr_info(text: &str) -> Self {
        let mut info = Self::default();
        let mut section = "";
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if let Some(name) = line.strip_prefix("section=") {
                section = name;
                continue;
            }
            let (key, value) = line.split_once('|').unwrap_or((line, ""));
            match section {
                "system_info" => match key {
                    "gsr_version" => info.version = parse_version(value),
                    "display_server" => info.display_server = value.to_owned(),
                    "supports_app_audio" => info.app_audio = value == "yes",
                    _ => {}
                },
                "gpu_info" if key == "vendor" => info.vendor = value.to_owned(),
                "video_codecs" => info.codecs.push(key.to_owned()),
                "containers" => info.containers.push(key.to_owned()),
                "capture_options" if !key.starts_with('/') => {
                    if let Some((w, h)) = value
                        .split_once('x')
                        .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    {
                        info.screens.push(Screen {
                            name: key.to_owned(),
                            width: w,
                            height: h,
                        });
                    }
                }
                _ => {}
            }
        }
        info
    }

    pub fn recent_enough(&self) -> bool {
        self.version.is_some_and(|v| v >= MIN_GSR_VERSION)
    }

    pub fn encodes(&self, codec: ReplayCodec) -> bool {
        if codec == ReplayCodec::Lossless {
            return ReplayCodec::HARDWARE_LOSSY
                .iter()
                .any(|&c| self.encodes(c));
        }
        self.codecs.iter().any(|c| c == codec.as_gsr_str())
    }

    pub fn codec_for(&self, wanted: ReplayCodec) -> Option<ReplayCodec> {
        if wanted == ReplayCodec::Lossless {
            return ReplayCodec::HARDWARE_LOSSY
                .into_iter()
                .find(|&c| self.encodes(c));
        }
        std::iter::once(wanted)
            .chain(ReplayCodec::HARDWARE_LOSSY)
            .find(|&c| self.encodes(c))
    }

    pub fn encodes_vulkan(&self, codec: ReplayCodec) -> bool {
        let base = codec.as_gsr_str();
        self.codecs
            .iter()
            .any(|c| c.strip_suffix("_vulkan") == Some(base))
    }

    pub fn is_nvidia(&self) -> bool {
        self.vendor.eq_ignore_ascii_case("nvidia")
    }

    pub fn uses_vulkan(&self, encoder: ReplayEncoder, codec: ReplayCodec) -> bool {
        let wanted = match encoder {
            ReplayEncoder::Vulkan => true,
            ReplayEncoder::Auto => self.is_nvidia(),
            ReplayEncoder::Native => false,
        };
        wanted && self.encodes_vulkan(codec)
    }

    pub fn supports_lossless(&self) -> bool {
        self.encodes(ReplayCodec::Hevc) || self.encodes(ReplayCodec::H264)
    }

    pub fn version_text(&self) -> String {
        self.version
            .map(|(a, b, c)| format!("{a}.{b}.{c}"))
            .unwrap_or_default()
    }
}

pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text
        .trim()
        .split(['.', '-'])
        .map(|p| p.parse::<u32>().ok());
    let major = parts.next()??;
    let minor = parts.next().flatten().unwrap_or(0);
    let patch = parts.next().flatten().unwrap_or(0);
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_INFO: &str = "\
section=system_info
display_server|wayland
supports_app_audio|yes
gsr_version|6.1.4
section=gpu_info
vendor|nvidia
section=video_codecs
h264
h264_software
hevc
av1_10bit
hevc_vulkan
section=containers
mp4
mkv
section=capture_options
DP-1|3440x1440
HDMI-A-1|1920x1080
region
/dev/video0|1280x720@10hz|yuyv
portal
";

    #[test]
    fn parses_gsr_info_sections_and_filters_non_monitors() {
        let info = HardwareInfo::parse_gsr_info(SAMPLE_INFO);
        assert_eq!(info.version, Some((6, 1, 4)));
        assert_eq!(info.display_server, "wayland");
        assert!(info.recent_enough());
        assert!(info.app_audio);
        assert!(info.is_nvidia());
        assert!(info.supports_lossless());
        assert_eq!(info.containers, ["mp4", "mkv"]);
        assert_eq!(
            info.screens,
            [
                Screen {
                    name: "DP-1".into(),
                    width: 3440,
                    height: 1440,
                },
                Screen {
                    name: "HDMI-A-1".into(),
                    width: 1920,
                    height: 1080,
                },
            ]
        );
        assert!(info.encodes(ReplayCodec::Hevc));
        assert!(!info.encodes(ReplayCodec::Av1));
        assert_eq!(info.codec_for(ReplayCodec::Av1), Some(ReplayCodec::Hevc));
        assert_eq!(info.codec_for(ReplayCodec::Lossless), Some(ReplayCodec::Hevc));
        assert_eq!(info.version_text(), "6.1.4");
    }

    #[test]
    fn vulkan_selection_prefers_nvidia_auto_and_explicit_vulkan() {
        let info = HardwareInfo::parse_gsr_info(SAMPLE_INFO);
        assert!(info.uses_vulkan(ReplayEncoder::Auto, ReplayCodec::Hevc));
        assert!(!info.uses_vulkan(ReplayEncoder::Auto, ReplayCodec::H264));
        assert!(!info.uses_vulkan(ReplayEncoder::Native, ReplayCodec::Hevc));

        let amd = HardwareInfo {
            vendor: "amd".into(),
            ..info
        };
        assert!(!amd.uses_vulkan(ReplayEncoder::Auto, ReplayCodec::Hevc));
        assert!(amd.uses_vulkan(ReplayEncoder::Vulkan, ReplayCodec::Hevc));
    }

    #[test]
    fn rejects_old_versions_and_software_only_codecs() {
        assert!(!HardwareInfo::parse_gsr_info("section=system_info\ngsr_version|5.13.8\n").recent_enough());
        assert!(!HardwareInfo::parse_gsr_info("").recent_enough());
        assert_eq!(
            HardwareInfo::parse_gsr_info("section=video_codecs\nh264_software\n")
                .codec_for(ReplayCodec::H264),
            None
        );
    }
}
