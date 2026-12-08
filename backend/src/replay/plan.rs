use super::{
    config::{
        MAX_BITRATE_KBPS, MIN_BITRATE_KBPS, ReplayAudio, ReplayCodec, ReplayContainer,
        ReplayOptions, ReplayQuality, ReplayStorage,
    },
    info::Screen,
};
use std::{ffi::OsString, path::PathBuf};

const KEYINT_SECS: u32 = 2;
const MB: u64 = 1024 * 1024;
const PROCESS_BYTES_NVENC: u64 = 130 * MB;
const PROCESS_BYTES_VULKAN_NVIDIA: u64 = 90 * MB;
const PROCESS_BYTES_OTHER: u64 = 40 * MB;
const PROCESS_BYTES_AUDIO: u64 = 15 * MB;
const VRAM_BASE_NVIDIA: u64 = 160 * MB;
const VRAM_BASE_OTHER: u64 = 40 * MB;

fn vram_per_megapixel(codec: ReplayCodec, nvidia: bool, vulkan: bool) -> u64 {
    match (nvidia, vulkan, codec) {
        (true, true, _) => 8 * MB,
        (true, false, ReplayCodec::H264) => 44 * MB,
        (true, false, ReplayCodec::Hevc | ReplayCodec::Lossless) => 20 * MB,
        (true, false, ReplayCodec::Av1) => 29 * MB,
        (false, ..) => 18 * MB,
    }
}

fn bits_per_pixel(quality: ReplayQuality) -> f64 {
    match quality {
        ReplayQuality::Low => 0.05,
        ReplayQuality::Balanced => 0.08,
        ReplayQuality::High => 0.12,
        ReplayQuality::Ultra => 0.20,
        ReplayQuality::Lossless => 0.55,
    }
}

fn codec_factor(codec: ReplayCodec) -> f64 {
    match codec {
        ReplayCodec::H264 => 1.0,
        ReplayCodec::Hevc => 0.7,
        ReplayCodec::Av1 => 0.6,
        ReplayCodec::Lossless => 0.85,
    }
}

pub fn video_size(opts: &ReplayOptions, width: u32, height: u32) -> (u32, u32) {
    let even = |n: f64| ((n / 2.).round() as u32 * 2).max(2);
    match opts.resolution.limit() {
        Some((lw, lh)) if width > lw || height > lh => {
            let scale =
                (f64::from(lw) / f64::from(width)).min(f64::from(lh) / f64::from(height));
            (
                even(f64::from(width) * scale),
                even(f64::from(height) * scale),
            )
        }
        _ => (even(f64::from(width)), even(f64::from(height))),
    }
}

pub fn video_kbps(opts: &ReplayOptions, codec: ReplayCodec, width: u32, height: u32) -> u32 {
    if !opts.is_lossless()
        && let Some(custom) = opts.custom_bitrate_kbps
    {
        return custom.clamp(MIN_BITRATE_KBPS, MAX_BITRATE_KBPS);
    }
    let effective_quality = if opts.is_lossless() {
        ReplayQuality::Lossless
    } else {
        opts.quality
    };
    let bits = f64::from(width)
        * f64::from(height)
        * f64::from(opts.fps)
        * bits_per_pixel(effective_quality)
        * codec_factor(codec);
    let kbps = (bits / 1000. / 500.).round() as u32 * 500;
    let max_kbps = if opts.is_lossless() {
        500_000
    } else {
        MAX_BITRATE_KBPS
    };
    kbps.clamp(MIN_BITRATE_KBPS, max_kbps)
}

pub fn audio_tracks(opts: &ReplayOptions) -> u32 {
    u32::from(opts.audio != ReplayAudio::Off) + u32::from(opts.microphone)
}

pub fn buffer_seconds(opts: &ReplayOptions) -> u32 {
    opts.duration_secs + opts.overlay_trim_margin_secs
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Encoding {
    pub codec: ReplayCodec,
    pub vulkan: bool,
    pub lossless: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estimate {
    pub width: u32,
    pub height: u32,
    pub video_kbps: u32,
    pub ram_bytes: u64,
    pub vram_bytes: u64,
    pub file_bytes: u64,
    pub disk_bytes_per_sec: u64,
}

pub fn estimate(
    opts: &ReplayOptions,
    encoding: Encoding,
    screen_w: u32,
    screen_h: u32,
    vendor: &str,
) -> Estimate {
    let (width, height) = video_size(opts, screen_w, screen_h);
    let video_kbps = video_kbps(opts, encoding.codec, width, height);
    let bytes_per_sec =
        u64::from(video_kbps + audio_tracks(opts) * opts.audio_bitrate_kbps) * 125;
    let in_ram = opts.storage == ReplayStorage::Ram;
    let buffer = if in_ram {
        u64::from(buffer_seconds(opts) + KEYINT_SECS) * bytes_per_sec * 21 / 20
    } else {
        0
    };
    let nvidia = vendor.eq_ignore_ascii_case("nvidia");
    let process = match (nvidia, encoding.vulkan) {
        (true, false) => PROCESS_BYTES_NVENC,
        (true, true) => PROCESS_BYTES_VULKAN_NVIDIA,
        (false, _) => PROCESS_BYTES_OTHER,
    };
    let audio = if audio_tracks(opts) > 0 {
        PROCESS_BYTES_AUDIO
    } else {
        0
    };
    let base = if nvidia {
        VRAM_BASE_NVIDIA
    } else {
        VRAM_BASE_OTHER
    };
    let vram_bytes = base
        + vram_per_megapixel(encoding.codec, nvidia, encoding.vulkan)
            * u64::from(width)
            * u64::from(height)
            / 1_000_000;
    Estimate {
        width,
        height,
        video_kbps,
        ram_bytes: buffer + process + audio,
        vram_bytes,
        file_bytes: u64::from(opts.duration_secs) * bytes_per_sec,
        disk_bytes_per_sec: if in_ram { 0 } else { bytes_per_sec },
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024. * 1024. * 1024.;
    const MIB: f64 = 1024. * 1024.;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.0} MiB", b / MIB)
    } else {
        format!("{:.0} KiB", b / 1024.)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub screen: Screen,
    pub fps: u32,
    pub container: ReplayContainer,
    pub encoding: Encoding,
    pub video_kbps: u32,
    pub scale_to: Option<(u32, u32)>,
    pub buffer_seconds: u32,
    pub storage: ReplayStorage,
    pub audio: Vec<String>,
    pub audio_bitrate_kbps: u32,
    pub out_dir: PathBuf,
    pub socket: PathBuf,
}

impl Plan {
    pub fn new(
        opts: &ReplayOptions,
        screen: Screen,
        encoding: Encoding,
        game_audio: Option<String>,
        out_dir: PathBuf,
        socket: PathBuf,
    ) -> Self {
        let (w, h) = video_size(opts, screen.width, screen.height);
        let scaled = w < screen.width || h < screen.height;
        let mut audio = Vec::new();
        match opts.audio {
            ReplayAudio::Game => audio.extend(game_audio),
            ReplayAudio::All => audio.push("default_output".into()),
            ReplayAudio::Off => {}
        }
        if opts.microphone {
            audio.push("default_input".into());
        }
        Self {
            fps: opts.fps,
            container: opts.effective_container(),
            encoding,
            video_kbps: video_kbps(opts, encoding.codec, w, h),
            scale_to: scaled.then_some((w, h)),
            buffer_seconds: buffer_seconds(opts),
            storage: opts.storage,
            audio,
            audio_bitrate_kbps: opts.audio_bitrate_kbps,
            out_dir,
            socket,
            screen,
        }
    }

    pub fn codec_arg(&self) -> String {
        let base = self.encoding.codec.as_gsr_str();
        if self.encoding.vulkan {
            format!("{base}_vulkan")
        } else {
            base.to_owned()
        }
    }

    pub fn args(&self) -> Vec<OsString> {
        let mut args: Vec<OsString> = Vec::new();
        let mut push = |k: &str, v: OsString| {
            args.push(k.into());
            args.push(v);
        };
        push("-w", self.screen.name.clone().into());
        push("-c", self.container.as_str().into());
        push("-k", self.codec_arg().into());
        if self.encoding.lossless {
            push("-bm", "qp".into());
            push("-q", "ultra".into());
            push("-cr", "full".into());
            push("-tune", "quality".into());
        } else {
            push("-bm", "cbr".into());
            push("-q", self.video_kbps.to_string().into());
        }
        push("-f", self.fps.to_string().into());
        push("-fm", "vfr".into());
        push("-r", self.buffer_seconds.to_string().into());
        push("-replay-storage", self.storage.as_str().into());
        push("-encoder", "gpu".into());
        push("-cursor", "no".into());
        push("-v", "no".into());
        if let Some((w, h)) = self.scale_to {
            push("-s", format!("{w}x{h}").into());
        }
        for source in &self.audio {
            push("-a", source.into());
        }
        if !self.audio.is_empty() {
            push("-ac", "opus".into());
            push("-ab", self.audio_bitrate_kbps.to_string().into());
        }
        push("-o", self.out_dir.clone().into_os_string());
        push("-ipc", self.socket.clone().into_os_string());
        args
    }
}

pub fn app_audio(names: &[String]) -> Option<String> {
    let list: Vec<String> = names
        .iter()
        .filter(|n| !n.is_empty() && !n.contains('|'))
        .map(|n| format!("app:{n}"))
        .collect();
    (!list.is_empty()).then(|| list.join("|"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::replay::config::ReplayResolution;

    const H264: Encoding = Encoding {
        codec: ReplayCodec::H264,
        vulkan: false,
        lossless: false,
    };

    fn screen(w: u32, h: u32) -> Screen {
        Screen {
            name: "DP-1".into(),
            width: w,
            height: h,
        }
    }

    fn native() -> ReplayOptions {
        ReplayOptions {
            resolution: ReplayResolution::Native,
            ..Default::default()
        }
    }

    #[test]
    fn scaling_preserves_aspect_ratio_and_even_dimensions() {
        let mut opts = native();
        assert_eq!(video_size(&opts, 3440, 1440), (3440, 1440));
        opts.resolution = ReplayResolution::P1080;
        assert_eq!(video_size(&opts, 3440, 1440), (1920, 804));
        assert_eq!(video_size(&opts, 2560, 1440), (1920, 1080));
        assert_eq!(video_size(&opts, 1920, 1080), (1920, 1080));
        assert_eq!(video_size(&ReplayOptions::default(), 3840, 2160), (2560, 1440));
    }

    #[test]
    fn bitrate_tracks_quality_codec_and_custom_override() {
        let mut opts = native();
        assert_eq!(video_kbps(&opts, ReplayCodec::H264, 1920, 1080), 10_000);
        assert_eq!(video_kbps(&opts, ReplayCodec::Hevc, 2560, 1440), 12_500);
        opts.custom_bitrate_kbps = Some(42_000);
        assert_eq!(video_kbps(&opts, ReplayCodec::Hevc, 2560, 1440), 42_000);
        opts.quality = ReplayQuality::Lossless;
        assert!(video_kbps(&opts, ReplayCodec::Hevc, 1920, 1080) > 42_000);
    }

    #[test]
    fn memory_estimate_accounts_for_storage_margin_and_vulkan() {
        let opts = ReplayOptions {
            overlay_trim_margin_secs: 10,
            ..native()
        };
        let ram = estimate(&opts, H264, 2560, 1440, "nvidia");
        let disk = estimate(
            &ReplayOptions {
                storage: ReplayStorage::Disk,
                ..opts.clone()
            },
            H264,
            2560,
            1440,
            "nvidia",
        );
        assert!(ram.ram_bytes > disk.ram_bytes);
        assert_eq!(ram.disk_bytes_per_sec, 0);
        assert!(disk.disk_bytes_per_sec > 0);
        assert_eq!(ram.vram_bytes, disk.vram_bytes);

        let vulkan = estimate(
            &opts,
            Encoding {
                vulkan: true,
                ..H264
            },
            3440,
            1440,
            "nvidia",
        );
        let nvenc = estimate(&opts, H264, 3440, 1440, "nvidia");
        assert!(vulkan.ram_bytes < nvenc.ram_bytes);
        assert!(vulkan.vram_bytes < nvenc.vram_bytes);
    }

    #[test]
    fn args_generate_cbr_and_lossless_hardware_flags() {
        let opts = ReplayOptions {
            resolution: ReplayResolution::P1080,
            microphone: true,
            audio_bitrate_kbps: 192,
            ..native()
        };
        let plan = Plan::new(
            &opts,
            screen(2560, 1440),
            H264,
            app_audio(&["eldenring.exe".into(), "bad|name".into()]),
            "/tmp/replay".into(),
            "/run/gsr.sock".into(),
        );
        let joined = plan
            .args()
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(joined.contains("-w DP-1 -c mp4 -k h264 -bm cbr -q 10000 -f 60 -fm vfr -r 35 -replay-storage ram -encoder gpu"));
        assert!(joined.contains("-s 1920x1080"));
        assert!(joined.contains("-a app:eldenring.exe -a default_input -ac opus -ab 192"));
        assert!(!joined.contains("fallback-cpu"));

        let lossless_opts = ReplayOptions {
            codec: ReplayCodec::Lossless,
            audio: ReplayAudio::Off,
            storage: ReplayStorage::Disk,
            overlay_trim_margin_secs: 0,
            ..native()
        };
        let lossless_plan = Plan::new(
            &lossless_opts,
            screen(1920, 1080),
            Encoding {
                codec: ReplayCodec::Hevc,
                vulkan: true,
                lossless: true,
            },
            None,
            "/tmp/replay".into(),
            "/run/gsr.sock".into(),
        );
        let joined = lossless_plan
            .args()
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(joined.contains("-c mkv -k hevc_vulkan -bm qp -q ultra -cr full -tune quality"));
        assert!(joined.contains("-r 30 -replay-storage disk"));
        assert!(!joined.contains("-a "));
    }
}
