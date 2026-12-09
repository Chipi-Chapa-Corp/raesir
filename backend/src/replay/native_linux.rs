#![cfg(target_os = "linux")]

use super::{
    backend::{BackendCapability, RecorderState, ReplayBackend, RunningRecorder},
    config::{
        ReplayAudio, ReplayCodec, ReplayContainer, ReplayOptions, ReplayQuality, ReplayResolution,
    },
    gst_ffi::{BusEvent, GST_CLOCK_TIME_NONE, GST_STATE_PLAYING, GstLib},
    info::{HardwareInfo, Screen},
    portal::{self, PortalScreenCast},
    ring::{ReplayRingBuffer, ReplaySnapshot},
};
use std::{
    fs,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const RAM_BUDGET_MB: u32 = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectedEncoder {
    VaHevc,
    NvHevc,
    VaH264,
    NvH264,
    VaAv1,
    NvAv1,
    X264,
}

impl SelectedEncoder {
    fn codec(self) -> ReplayCodec {
        match self {
            Self::VaHevc | Self::NvHevc => ReplayCodec::Hevc,
            Self::VaH264 | Self::NvH264 | Self::X264 => ReplayCodec::H264,
            Self::VaAv1 | Self::NvAv1 => ReplayCodec::Av1,
        }
    }

    fn is_va(self) -> bool {
        matches!(self, Self::VaHevc | Self::VaH264 | Self::VaAv1)
    }

    fn is_hardware(self) -> bool {
        !matches!(self, Self::X264)
    }

    fn parser(self) -> &'static str {
        match self.codec() {
            ReplayCodec::Hevc => "h265parse config-interval=-1",
            ReplayCodec::H264 => "h264parse config-interval=-1",
            ReplayCodec::Av1 => "av1parse",
            ReplayCodec::Lossless => "h265parse config-interval=-1",
        }
    }

    fn mux_parser(self) -> &'static str {
        match self.codec() {
            ReplayCodec::Hevc => "h265parse",
            ReplayCodec::H264 => "h264parse",
            ReplayCodec::Av1 => "av1parse",
            ReplayCodec::Lossless => "h265parse",
        }
    }

    fn pipeline_element(self, options: &ReplayOptions) -> String {
        let gop = (options.fps.clamp(24, 120) * 2).max(30);
        let quality = if options.is_lossless() {
            ReplayQuality::Lossless
        } else {
            options.quality
        };
        let custom_kbps = (!options.is_lossless())
            .then_some(options.custom_bitrate_kbps)
            .flatten();
        match self {
            Self::VaHevc => match custom_kbps {
                Some(kbps) => format!("vah265enc rate-control=vbr bitrate={kbps} key-int-max={gop}"),
                None => {
                    let (qpi, qpp) = va_qp_for_quality(quality);
                    format!("vah265enc rate-control=cqp qpi={qpi} qpp={qpp} key-int-max={gop}")
                }
            },
            Self::VaH264 => match custom_kbps {
                Some(kbps) => format!("vah264enc rate-control=vbr bitrate={kbps} key-int-max={gop}"),
                None => {
                    let (qpi, qpp) = va_qp_for_quality(quality);
                    format!("vah264enc rate-control=cqp qpi={qpi} qpp={qpp} key-int-max={gop}")
                }
            },
            Self::VaAv1 => match custom_kbps {
                Some(kbps) => format!("vaav1enc rate-control=vbr bitrate={kbps} key-int-max={gop}"),
                None => {
                    let (qpi, qpp) = va_qp_for_quality(quality);
                    format!("vaav1enc rate-control=cqp qpi={qpi} qpp={qpp} key-int-max={gop}")
                }
            },
            Self::NvHevc => match custom_kbps {
                Some(kbps) => format!("nvh265enc rc-mode=vbr bitrate={kbps} gop-size={gop}"),
                None => {
                    let qp = nv_qp_for_quality(quality);
                    format!("nvh265enc rc-mode=constqp qp-const={qp} gop-size={gop}")
                }
            },
            Self::NvH264 => match custom_kbps {
                Some(kbps) => format!("nvh264enc rc-mode=vbr bitrate={kbps} gop-size={gop}"),
                None => {
                    let qp = nv_qp_for_quality(quality);
                    format!("nvh264enc rc-mode=constqp qp-const={qp} gop-size={gop}")
                }
            },
            Self::NvAv1 => match custom_kbps {
                Some(kbps) => format!("nvav1enc rc-mode=vbr bitrate={kbps} gop-size={gop}"),
                None => {
                    let qp = nv_qp_for_quality(quality);
                    format!("nvav1enc rc-mode=constqp qp-const={qp} gop-size={gop}")
                }
            },
            Self::X264 => match custom_kbps {
                Some(kbps) => format!(
                    "x264enc speed-preset=ultrafast tune=zerolatency bitrate={kbps} key-int-max={gop}"
                ),
                None => {
                    let quant = match quality {
                        ReplayQuality::Lossless => 0,
                        ReplayQuality::Ultra => 16,
                        ReplayQuality::High => 20,
                        ReplayQuality::Balanced => 24,
                        ReplayQuality::Low => 28,
                    };
                    format!(
                        "x264enc speed-preset=ultrafast tune=zerolatency pass=quant quantizer={quant} key-int-max={gop}"
                    )
                }
            },
        }
    }
}

fn va_qp_for_quality(quality: ReplayQuality) -> (u32, u32) {
    match quality {
        ReplayQuality::Lossless => (1, 1),
        ReplayQuality::Ultra => (16, 17),
        ReplayQuality::High => (20, 22),
        ReplayQuality::Balanced => (24, 26),
        ReplayQuality::Low => (28, 30),
    }
}

fn nv_qp_for_quality(quality: ReplayQuality) -> u32 {
    match quality {
        ReplayQuality::Lossless => 0,
        ReplayQuality::Ultra => 16,
        ReplayQuality::High => 20,
        ReplayQuality::Balanced => 24,
        ReplayQuality::Low => 28,
    }
}

fn choose_encoder(gst: &GstLib, wanted: ReplayCodec) -> Option<SelectedEncoder> {
    let has = |name: &str| gst.has_element(name);
    let order: &[SelectedEncoder] = match wanted {
        ReplayCodec::Av1 => &[
            SelectedEncoder::VaAv1,
            SelectedEncoder::NvAv1,
            SelectedEncoder::VaHevc,
            SelectedEncoder::NvHevc,
            SelectedEncoder::VaH264,
            SelectedEncoder::NvH264,
            SelectedEncoder::X264,
        ],
        ReplayCodec::Hevc | ReplayCodec::Lossless => &[
            SelectedEncoder::VaHevc,
            SelectedEncoder::NvHevc,
            SelectedEncoder::VaH264,
            SelectedEncoder::NvH264,
            SelectedEncoder::VaAv1,
            SelectedEncoder::NvAv1,
            SelectedEncoder::X264,
        ],
        ReplayCodec::H264 => &[
            SelectedEncoder::VaH264,
            SelectedEncoder::NvH264,
            SelectedEncoder::VaHevc,
            SelectedEncoder::NvHevc,
            SelectedEncoder::VaAv1,
            SelectedEncoder::NvAv1,
            SelectedEncoder::X264,
        ],
    };
    order.iter().copied().find(|enc| match enc {
        SelectedEncoder::VaHevc => has("vah265enc") && has("vapostproc") && has("h265parse"),
        SelectedEncoder::NvHevc => has("nvh265enc") && has("h265parse"),
        SelectedEncoder::VaH264 => has("vah264enc") && has("vapostproc") && has("h264parse"),
        SelectedEncoder::NvH264 => has("nvh264enc") && has("h264parse"),
        SelectedEncoder::VaAv1 => has("vaav1enc") && has("vapostproc") && has("av1parse"),
        SelectedEncoder::NvAv1 => has("nvav1enc") && has("av1parse"),
        SelectedEncoder::X264 => has("x264enc") && has("h264parse"),
    })
}

fn detect_gpu_vendor() -> String {
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return "gpu".into();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let Ok(vendor_hex) = fs::read_to_string(entry.path().join("device/vendor")) else {
            continue;
        };
        let label = match vendor_hex.trim().to_ascii_lowercase().as_str() {
            "0x10de" => "nvidia",
            "0x1002" => "amd",
            "0x8086" => "intel",
            _ => continue,
        };
        found.push(label);
    }
    for pref in ["amd", "nvidia", "intel"] {
        if found.contains(&pref) {
            return pref.into();
        }
    }
    "gpu".into()
}

fn detect_drm_screens() -> Vec<Screen> {
    let mut screens = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return screens;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((_, connector)) = name.split_once('-') else {
            continue;
        };
        let status = fs::read_to_string(entry.path().join("status"))
            .unwrap_or_default()
            .trim()
            .to_owned();
        if status != "connected" {
            continue;
        }
        let modes = fs::read_to_string(entry.path().join("modes")).unwrap_or_default();
        let Some((width, height)) = modes.lines().next().and_then(|line| {
            let (w, h) = line.trim().split_once('x')?;
            let h_clean = h.split(['i', 'p', '@']).next()?;
            Some((w.parse::<u32>().ok()?, h_clean.parse::<u32>().ok()?))
        }) else {
            continue;
        };
        if !screens.iter().any(|s: &Screen| s.name == connector) {
            screens.push(Screen {
                name: connector.to_owned(),
                width,
                height,
            });
        }
    }
    if screens.is_empty() {
        screens.push(Screen {
            name: "Desktop".into(),
            width: 1920,
            height: 1080,
        });
    }
    screens
}

fn default_desktop_audio_monitor() -> Option<String> {
    let out = Command::new("pactl")
        .arg("get-default-sink")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sink = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!sink.is_empty()).then(|| format!("{sink}.monitor"))
}

fn scale_dims(cap: ReplayResolution, src_w: Option<u32>, src_h: Option<u32>) -> Option<(u32, u32)> {
    let (max_w, max_h) = cap.limit()?;
    match (src_w, src_h) {
        (Some(w), Some(h)) if w <= max_w && h <= max_h => None,
        (Some(w), Some(h)) if w > 0 && h > 0 => {
            let scale = (max_w as f64 / w as f64).min(max_h as f64 / h as f64);
            let out_w = ((w as f64 * scale).round() as u32 / 2) * 2;
            let out_h = ((h as f64 * scale).round() as u32 / 2) * 2;
            Some((out_w.max(320), out_h.max(240)))
        }
        _ => Some((max_w, max_h)),
    }
}

pub fn build_video_pipeline_desc(
    fd: i32,
    node_id: u32,
    encoder: SelectedEncoder,
    options: &ReplayOptions,
    src_w: Option<u32>,
    src_h: Option<u32>,
) -> String {
    let enc_str = encoder.pipeline_element(options);
    let parser = encoder.parser();
    let scale = scale_dims(options.resolution, src_w, src_h);
    let size_caps = match scale {
        Some((w, h)) => format!(",width={w},height={h}"),
        None => String::new(),
    };

    if encoder.is_va() {
        format!(
            "pipewiresrc fd={fd} path={node_id} do-timestamp=true keepalive-time=1000 resend-last=true \
             ! queue max-size-buffers=3 leaky=downstream \
             ! vapostproc \
             ! video/x-raw(memory:VAMemory),format=NV12{size_caps} \
             ! {enc_str} \
             ! {parser} \
             ! appsink name=vsink sync=false drop=false max-buffers=12"
        )
    } else {
        let scale_elem = if scale.is_some() {
            format!("videoscale ! video/x-raw,format=NV12{size_caps} !")
        } else {
            "video/x-raw,format=NV12 !".into()
        };
        format!(
            "pipewiresrc fd={fd} path={node_id} do-timestamp=true keepalive-time=1000 resend-last=true \
             ! queue max-size-buffers=3 leaky=downstream \
             ! videoconvert \
             ! {scale_elem} {enc_str} \
             ! {parser} \
             ! appsink name=vsink sync=false drop=false max-buffers=12"
        )
    }
}

fn build_audio_pipeline_desc(
    monitor_device: &str,
    container: ReplayContainer,
    bitrate_kbps: u32,
) -> String {
    let escaped = monitor_device.replace('"', "\\\"");
    let bps = bitrate_kbps.clamp(64, 320) * 1000;
    let enc = match container {
        ReplayContainer::Mp4 => format!("avenc_aac bitrate={bps} ! aacparse"),
        ReplayContainer::Mkv => format!("opusenc bitrate={bps}"),
    };
    format!(
        "pulsesrc device=\"{escaped}\" do-timestamp=true \
         ! queue max-size-time=500000000 leaky=downstream \
         ! audioconvert \
         ! audioresample \
         ! audio/x-raw,rate=48000,channels=2 \
         ! {enc} \
         ! appsink name=asink sync=false drop=false max-buffers=32"
    )
}

pub fn mux_snapshot_to_file(
    snapshot: &ReplaySnapshot,
    encoder: SelectedEncoder,
    container: ReplayContainer,
    out_path: &Path,
) -> Result<(), String> {
    let gst = GstLib::get()?;
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let muxer = match container {
        ReplayContainer::Mp4 => "mp4mux name=mux faststart=true",
        ReplayContainer::Mkv => "matroskamux name=mux",
    };
    let vparser = encoder.mux_parser();
    let escaped_path = out_path
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    let has_audio = snapshot.audio_caps.is_some() && !snapshot.audio.is_empty();

    let desc = if has_audio {
        format!(
            "appsrc name=vsrc format=time is-live=false block=true ! {vparser} ! queue ! mux. \
             appsrc name=asrc format=time is-live=false block=true ! queue ! mux. \
             {muxer} ! filesink location=\"{escaped_path}\""
        )
    } else {
        format!(
            "appsrc name=vsrc format=time is-live=false block=true ! {vparser} ! {muxer} ! filesink location=\"{escaped_path}\""
        )
    };

    let pipeline = gst.parse_pipeline(&desc)?;
    let vsrc = pipeline
        .by_name("vsrc")
        .ok_or("Mux pipeline missing vsrc")?;
    vsrc.set_appsrc_caps(&snapshot.video_caps)?;

    let asrc = if has_audio {
        let elem = pipeline
            .by_name("asrc")
            .ok_or("Mux pipeline missing asrc")?;
        if let Some(acaps) = &snapshot.audio_caps {
            elem.set_appsrc_caps(acaps)?;
        }
        Some(elem)
    } else {
        None
    };

    if pipeline.set_state(GST_STATE_PLAYING) == 0 {
        return Err("Could not start replay muxer pipeline".into());
    }

    let video_packets = snapshot.video.clone();
    let video_feeder = thread::Builder::new()
        .name("raesir-mux-v".into())
        .spawn(move || -> Result<(), String> {
            for pkt in &video_packets {
                vsrc.push_appsrc_packet(pkt)?;
            }
            vsrc.end_of_stream()
        })
        .map_err(|e| e.to_string())?;

    let audio_feeder = if let Some(asrc) = asrc {
        let audio_packets = snapshot.audio.clone();
        Some(
            thread::Builder::new()
                .name("raesir-mux-a".into())
                .spawn(move || -> Result<(), String> {
                    for pkt in &audio_packets {
                        asrc.push_appsrc_packet(pkt)?;
                    }
                    asrc.end_of_stream()
                })
                .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };

    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut mux_result = Err("Replay muxer timed out".to_owned());
    while std::time::Instant::now() < deadline {
        match pipeline.poll_bus(100_000_000) {
            BusEvent::Eos => {
                mux_result = Ok(());
                break;
            }
            BusEvent::Error(err) => {
                mux_result = Err(format!("Replay muxer failed: {err}"));
                break;
            }
            BusEvent::None => {}
        }
    }

    let _ = video_feeder.join();
    if let Some(af) = audio_feeder {
        let _ = af.join();
    }
    drop(pipeline);
    mux_result
}

pub struct NativeLinuxReplayBackend {
    data_dir: PathBuf,
}

impl NativeLinuxReplayBackend {
    pub fn new(data_dir: PathBuf) -> Self {
        Self { data_dir }
    }
}

impl ReplayBackend for NativeLinuxReplayBackend {
    fn name(&self) -> &'static str {
        "Raesir Native"
    }

    fn detect(&self) -> BackendCapability {
        let gst = match GstLib::get() {
            Ok(g) => g,
            Err(reason) => {
                return BackendCapability::Unavailable {
                    backend_name: self.name().into(),
                    reason,
                };
            }
        };

        if !gst.has_element("pipewiresrc") {
            return BackendCapability::Unavailable {
                backend_name: self.name().into(),
                reason: "PipeWire GStreamer source (pipewiresrc) is not available.".into(),
            };
        }
        if !gst.has_element("appsink") || !gst.has_element("appsrc") {
            return BackendCapability::Unavailable {
                backend_name: self.name().into(),
                reason: "GStreamer app elements are not available.".into(),
            };
        }

        let mut codecs = Vec::new();
        let mut has_va = false;
        let mut has_nv = false;
        if (gst.has_element("vah265enc") && gst.has_element("vapostproc"))
            || gst.has_element("nvh265enc")
        {
            if gst.has_element("vah265enc") {
                has_va = true;
            }
            if gst.has_element("nvh265enc") {
                has_nv = true;
            }
            codecs.push("hevc".into());
        }
        if (gst.has_element("vah264enc") && gst.has_element("vapostproc"))
            || gst.has_element("nvh264enc")
            || gst.has_element("x264enc")
        {
            if gst.has_element("vah264enc") {
                has_va = true;
            }
            if gst.has_element("nvh264enc") {
                has_nv = true;
            }
            codecs.push("h264".into());
        }
        if (gst.has_element("vaav1enc") && gst.has_element("vapostproc"))
            || gst.has_element("nvav1enc")
        {
            if gst.has_element("vaav1enc") {
                has_va = true;
            }
            if gst.has_element("nvav1enc") {
                has_nv = true;
            }
            codecs.push("av1".into());
        }

        if codecs.is_empty() {
            return BackendCapability::Unavailable {
                backend_name: self.name().into(),
                reason: "No supported video encoder was found in GStreamer.".into(),
            };
        }

        if !portal::available() {
            return BackendCapability::Unavailable {
                backend_name: self.name().into(),
                reason: "xdg-desktop-portal ScreenCast service is not running on this desktop."
                    .into(),
            };
        }

        let mut containers = Vec::new();
        if gst.has_element("mp4mux") {
            containers.push("mp4".into());
        }
        if gst.has_element("matroskamux") {
            containers.push("mkv".into());
        }

        let backend_label = if has_va {
            "Built-in (PipeWire + VA-API)"
        } else if has_nv {
            "Built-in (PipeWire + NVENC)"
        } else {
            "Built-in (PipeWire)"
        };

        let display_server = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            "wayland"
        } else {
            "x11"
        };

        let info = HardwareInfo {
            version: Some(gst.version()),
            display_server: display_server.into(),
            vendor: detect_gpu_vendor(),
            app_audio: gst.has_element("pulsesrc"),
            codecs,
            containers,
            screens: detect_drm_screens(),
        };

        BackendCapability::Ready {
            backend_name: backend_label.into(),
            info,
        }
    }

    fn start(
        &self,
        options: &ReplayOptions,
        _info: &HardwareInfo,
        _game_pids: &[u32],
        _game_audio_names: &[String],
        staging_dir: PathBuf,
        on_state: Arc<dyn Fn(RecorderState) + Send + Sync>,
    ) -> Result<Box<dyn RunningRecorder>, String> {
        let gst = GstLib::get()?;
        let encoder = choose_encoder(gst, options.codec)
            .ok_or("No compatible video encoder available in GStreamer")?;
        let container = options.container;
        let opts = options.clone();
        let data_dir = self.data_dir.clone();

        let ring = Arc::new(Mutex::new(ReplayRingBuffer::new(
            options.duration_secs + options.overlay_trim_margin_secs,
            RAM_BUDGET_MB,
        )));
        let state = Arc::new(Mutex::new(RecorderState::Starting));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let ring_worker = ring.clone();
        let state_worker = state.clone();
        let stop_worker = stop_flag.clone();
        let on_state_worker = on_state.clone();

        let worker = thread::Builder::new()
            .name("raesir-native-replay".into())
            .spawn(move || {
                run_native_session(
                    data_dir,
                    opts,
                    encoder,
                    ring_worker,
                    state_worker,
                    stop_worker,
                    on_state_worker,
                );
            })
            .map_err(|e| format!("Failed to spawn replay worker: {e}"))?;

        Ok(Box::new(NativeRunningRecorder {
            ring,
            encoder,
            container,
            staging_dir,
            state,
            stop_flag,
            worker: Mutex::new(Some(worker)),
        }))
    }
}

fn update_state(
    slot: &Arc<Mutex<RecorderState>>,
    cb: &Arc<dyn Fn(RecorderState) + Send + Sync>,
    next: RecorderState,
) {
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = next.clone();
    cb(next);
}

fn run_native_session(
    data_dir: PathBuf,
    options: ReplayOptions,
    encoder: SelectedEncoder,
    ring: Arc<Mutex<ReplayRingBuffer>>,
    state: Arc<Mutex<RecorderState>>,
    stop_flag: Arc<AtomicBool>,
    on_state: Arc<dyn Fn(RecorderState) + Send + Sync>,
) {
    let gst = match GstLib::get() {
        Ok(g) => g,
        Err(err) => {
            update_state(&state, &on_state, RecorderState::Failed(err));
            return;
        }
    };

    let portal_session: PortalScreenCast = match portal::open_screencast(&data_dir) {
        Ok(s) => s,
        Err(err) => {
            update_state(&state, &on_state, RecorderState::Failed(err));
            return;
        }
    };

    if stop_flag.load(Ordering::Relaxed) {
        update_state(&state, &on_state, RecorderState::Stopped);
        return;
    }

    let video_desc = build_video_pipeline_desc(
        portal_session.pipewire_fd.as_raw_fd(),
        portal_session.node_id,
        encoder,
        &options,
        portal_session.width,
        portal_session.height,
    );

    let video_pipeline = match gst.parse_pipeline(&video_desc) {
        Ok(p) => p,
        Err(err) => {
            update_state(&state, &on_state, RecorderState::Failed(err));
            return;
        }
    };

    let Some(vsink) = video_pipeline.by_name("vsink") else {
        update_state(
            &state,
            &on_state,
            RecorderState::Failed("Video appsink missing from pipeline".into()),
        );
        return;
    };

    if video_pipeline.set_state(GST_STATE_PLAYING) == 0 {
        update_state(
            &state,
            &on_state,
            RecorderState::Failed("Could not start PipeWire video capture pipeline".into()),
        );
        return;
    }

    let audio_handle = if options.audio != ReplayAudio::Off
        && gst.has_element("pulsesrc")
        && let Some(monitor) = default_desktop_audio_monitor()
    {
        let adesc = build_audio_pipeline_desc(&monitor, options.container, options.audio_bitrate_kbps);
        gst.parse_pipeline(&adesc).ok().and_then(|ap| {
            let asink = ap.by_name("asink")?;
            if ap.set_state(GST_STATE_PLAYING) == 0 {
                return None;
            }
            let ring_a = ring.clone();
            let stop_a = stop_flag.clone();
            let jh = thread::Builder::new()
                .name("raesir-replay-audio".into())
                .spawn(move || {
                    let mut caps_recorded = false;
                    while !stop_a.load(Ordering::Relaxed) {
                        if let Some(sample) = asink.try_pull_sample(100_000_000) {
                            let mut guard = ring_a.lock().unwrap_or_else(|e| e.into_inner());
                            if !caps_recorded
                                && let Some(caps) = sample.caps
                            {
                                guard.set_audio_caps(caps);
                                caps_recorded = true;
                            }
                            if sample.packet.pts_ns != GST_CLOCK_TIME_NONE {
                                guard.push_audio(sample.packet);
                            }
                        } else if asink.is_eos() {
                            break;
                        }
                    }
                    drop(asink);
                    drop(ap);
                })
                .ok()?;
            Some(jh)
        })
    } else {
        None
    };

    let monitor_label = match (portal_session.width, portal_session.height) {
        (Some(w), Some(h)) => format!("Desktop {w}×{h}"),
        _ => "Desktop".into(),
    };
    update_state(
        &state,
        &on_state,
        RecorderState::Recording {
            monitor: monitor_label,
            codec: encoder.codec(),
            vulkan: encoder.is_hardware() && !encoder.is_va(),
            lossless: options.is_lossless(),
        },
    );

    let mut caps_recorded = false;
    while !stop_flag.load(Ordering::Relaxed) {
        if let Some(sample) = vsink.try_pull_sample(100_000_000) {
            let mut guard = ring.lock().unwrap_or_else(|e| e.into_inner());
            if !caps_recorded
                && let Some(caps) = sample.caps
            {
                guard.set_video_caps(caps);
                caps_recorded = true;
            }
            if sample.packet.pts_ns != GST_CLOCK_TIME_NONE {
                guard.push_video(sample.packet);
            }
            continue;
        }
        match video_pipeline.poll_bus(0) {
            BusEvent::Error(err) => {
                update_state(&state, &on_state, RecorderState::Failed(err));
                break;
            }
            BusEvent::Eos => break,
            BusEvent::None => {
                if vsink.is_eos() {
                    break;
                }
            }
        }
    }

    stop_flag.store(true, Ordering::Relaxed);
    drop(vsink);
    drop(video_pipeline);
    if let Some(ah) = audio_handle {
        let _ = ah.join();
    }
    drop(portal_session);

    let current = state.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if !matches!(current, RecorderState::Failed(_)) {
        update_state(&state, &on_state, RecorderState::Stopped);
    }
}

struct NativeRunningRecorder {
    ring: Arc<Mutex<ReplayRingBuffer>>,
    encoder: SelectedEncoder,
    container: ReplayContainer,
    staging_dir: PathBuf,
    state: Arc<Mutex<RecorderState>>,
    stop_flag: Arc<AtomicBool>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl RunningRecorder for NativeRunningRecorder {
    fn state(&self) -> RecorderState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn save(&self, seconds: u32) -> Result<PathBuf, String> {
        let snapshot = self
            .ring
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot(seconds)?;

        fs::create_dir_all(&self.staging_dir).map_err(|e| e.to_string())?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let out_path = self
            .staging_dir
            .join(format!("replay-{ts}.{}", self.container.as_str()));
        mux_snapshot_to_file(&snapshot, self.encoder, self.container, &out_path)?;
        Ok(out_path)
    }

    fn stop(&self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
    }
}

impl Drop for NativeRunningRecorder {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn va_pipeline_uses_zero_copy_vamemory_and_cqp() {
        let opts = ReplayOptions {
            quality: ReplayQuality::Ultra,
            fps: 60,
            resolution: ReplayResolution::P1080,
            ..Default::default()
        };
        let desc = build_video_pipeline_desc(
            42,
            99,
            SelectedEncoder::VaHevc,
            &opts,
            Some(2560),
            Some(1440),
        );
        assert!(desc.contains("pipewiresrc fd=42 path=99"));
        assert!(desc.contains("vapostproc"));
        assert!(desc.contains("video/x-raw(memory:VAMemory),format=NV12,width=1920,height=1080"));
        assert!(desc.contains("vah265enc rate-control=cqp qpi=16 qpp=17 key-int-max=120"));
        assert!(desc.contains("h265parse config-interval=-1"));
        assert!(desc.contains("appsink name=vsink"));
    }

    #[test]
    fn scale_dims_preserves_aspect_ratio_and_never_upscales() {
        assert_eq!(scale_dims(ReplayResolution::Native, Some(2560), Some(1440)), None);
        assert_eq!(scale_dims(ReplayResolution::P1080, Some(1920), Some(1080)), None);
        assert_eq!(
            scale_dims(ReplayResolution::P1080, Some(3440), Some(1440)),
            Some((1920, 804))
        );
    }

    #[test]
    fn encodes_buffers_and_muxes_real_mp4_when_gstreamer_is_present() {
        let Ok(gst) = GstLib::get() else {
            return;
        };
        let Some(enc) = choose_encoder(gst, ReplayCodec::Hevc) else {
            return;
        };
        if !gst.has_element("videotestsrc") || !gst.has_element("mp4mux") {
            return;
        }
        let opts = ReplayOptions {
            fps: 30,
            quality: ReplayQuality::Balanced,
            ..Default::default()
        };
        let enc_elem = enc.pipeline_element(&opts);
        let parser = enc.parser();
        let desc = if enc.is_va() {
            format!(
                "videotestsrc num-buffers=45 ! video/x-raw,width=640,height=360,framerate=30/1 ! vapostproc ! video/x-raw(memory:VAMemory),format=NV12 ! {enc_elem} ! {parser} ! appsink name=vsink sync=false"
            )
        } else {
            format!(
                "videotestsrc num-buffers=45 ! video/x-raw,width=640,height=360,framerate=30/1,format=NV12 ! {enc_elem} ! {parser} ! appsink name=vsink sync=false"
            )
        };
        let pipeline = gst.parse_pipeline(&desc).unwrap();
        let vsink = pipeline.by_name("vsink").unwrap();
        assert_ne!(pipeline.set_state(GST_STATE_PLAYING), 0);

        let mut ring = ReplayRingBuffer::new(10, 64);
        while let Some(sample) = vsink.try_pull_sample(2_000_000_000) {
            if let Some(caps) = sample.caps {
                ring.set_video_caps(caps);
            }
            if sample.packet.pts_ns != GST_CLOCK_TIME_NONE {
                ring.push_video(sample.packet);
            }
            if vsink.is_eos() {
                break;
            }
        }
        drop(vsink);
        drop(pipeline);

        assert!(ring.video_len() >= 10, "expected encoded frames in ring");
        let snap = ring.snapshot(5).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mp4 = dir.path().join("replay.mp4");
        mux_snapshot_to_file(&snap, enc, ReplayContainer::Mp4, &mp4).unwrap();
        let bytes = fs::read(&mp4).unwrap();
        assert!(bytes.len() > 1024, "muxed mp4 too small: {}", bytes.len());
        assert!(bytes.windows(4).any(|w| w == b"ftyp"));
        assert!(bytes.windows(4).any(|w| w == b"moov"));
    }
}
