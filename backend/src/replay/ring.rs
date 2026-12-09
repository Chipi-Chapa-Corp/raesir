use std::collections::VecDeque;

pub const NS_PER_SEC: u64 = 1_000_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompressedPacket {
    pub pts_ns: u64,
    pub dts_ns: u64,
    pub duration_ns: u64,
    pub keyframe: bool,
    pub header: bool,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct ReplaySnapshot {
    pub video_caps: String,
    pub audio_caps: Option<String>,
    pub video: Vec<CompressedPacket>,
    pub audio: Vec<CompressedPacket>,
}

pub struct ReplayRingBuffer {
    video: VecDeque<CompressedPacket>,
    audio: VecDeque<CompressedPacket>,
    video_headers: Vec<CompressedPacket>,
    video_caps: Option<String>,
    audio_caps: Option<String>,
    video_bytes: usize,
    audio_bytes: usize,
    max_duration_ns: u64,
    max_bytes: usize,
}

impl ReplayRingBuffer {
    pub fn new(duration_secs: u32, max_ram_mb: u32) -> Self {
        let extra_secs = 4u64;
        let max_duration_ns = (u64::from(duration_secs.max(5)) + extra_secs) * NS_PER_SEC;
        let max_bytes = (max_ram_mb.max(64) as usize) * 1024 * 1024;
        Self {
            video: VecDeque::new(),
            audio: VecDeque::new(),
            video_headers: Vec::new(),
            video_caps: None,
            audio_caps: None,
            video_bytes: 0,
            audio_bytes: 0,
            max_duration_ns,
            max_bytes,
        }
    }

    pub fn set_video_caps(&mut self, caps: String) {
        self.video_caps = Some(caps);
    }

    pub fn set_audio_caps(&mut self, caps: String) {
        self.audio_caps = Some(caps);
    }

    pub fn push_video(&mut self, packet: CompressedPacket) {
        if packet.header && (packet.pts_ns == u64::MAX || packet.duration_ns == 0) {
            self.video_headers.push(packet);
            return;
        }
        if self.video.is_empty() && !packet.keyframe {
            return;
        }
        self.video_bytes += packet.data.len();
        self.video.push_back(packet);
        self.evict();
    }

    pub fn push_audio(&mut self, packet: CompressedPacket) {
        self.audio_bytes += packet.data.len();
        self.audio.push_back(packet);
        self.evict_audio();
    }

    pub fn total_bytes(&self) -> usize {
        self.video_bytes + self.audio_bytes
    }

    pub fn video_len(&self) -> usize {
        self.video.len()
    }

    fn evict(&mut self) {
        let Some(latest_pts) = self.video.back().map(|p| p.pts_ns) else {
            return;
        };
        let min_pts = latest_pts.saturating_sub(self.max_duration_ns);

        loop {
            let Some(next_kf_idx) = self
                .video
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, p)| p.keyframe)
                .map(|(idx, _)| idx)
            else {
                break;
            };
            let next_kf_pts = self.video[next_kf_idx].pts_ns;
            let over_time = next_kf_pts <= min_pts;
            let over_bytes = self.total_bytes() > self.max_bytes;
            if !over_time && !over_bytes {
                break;
            }
            for _ in 0..next_kf_idx {
                if let Some(dropped) = self.video.pop_front() {
                    self.video_bytes = self.video_bytes.saturating_sub(dropped.data.len());
                }
            }
        }
        self.evict_audio();
    }

    fn evict_audio(&mut self) {
        let Some(oldest_video_pts) = self.video.front().map(|p| p.pts_ns) else {
            while self.audio_bytes > self.max_bytes / 8 {
                if let Some(dropped) = self.audio.pop_front() {
                    self.audio_bytes = self.audio_bytes.saturating_sub(dropped.data.len());
                } else {
                    break;
                }
            }
            return;
        };
        let audio_floor = oldest_video_pts.saturating_sub(NS_PER_SEC);
        while let Some(front) = self.audio.front() {
            if front.pts_ns < audio_floor {
                if let Some(dropped) = self.audio.pop_front() {
                    self.audio_bytes = self.audio_bytes.saturating_sub(dropped.data.len());
                }
            } else {
                break;
            }
        }
    }

    pub fn snapshot(&self, duration_secs: u32) -> Result<ReplaySnapshot, String> {
        let video_caps = self
            .video_caps
            .clone()
            .ok_or_else(|| "Replay buffer has not received any video frames yet".to_owned())?;
        let Some(latest_pts) = self.video.back().map(|p| p.pts_ns) else {
            return Err("Replay buffer is empty — wait a moment after game launch".into());
        };

        let window_ns = u64::from(duration_secs.max(1)) * NS_PER_SEC;
        let target_start = latest_pts.saturating_sub(window_ns);

        let mut start_idx = 0usize;
        for (idx, pkt) in self.video.iter().enumerate() {
            if pkt.keyframe {
                if pkt.pts_ns <= target_start {
                    start_idx = idx;
                } else {
                    break;
                }
            }
        }

        let base_pts = self.video[start_idx].pts_ns;

        let mut video = Vec::with_capacity(self.video_headers.len() + (self.video.len() - start_idx));
        for hdr in &self.video_headers {
            let mut h = hdr.clone();
            h.pts_ns = 0;
            h.dts_ns = 0;
            video.push(h);
        }
        for pkt in self.video.iter().skip(start_idx) {
            let mut copy = pkt.clone();
            copy.pts_ns = copy.pts_ns.saturating_sub(base_pts);
            copy.dts_ns = if copy.dts_ns == u64::MAX {
                u64::MAX
            } else {
                copy.dts_ns.saturating_sub(base_pts)
            };
            video.push(copy);
        }

        let mut audio = Vec::new();
        let audio_caps = if let Some(acaps) = &self.audio_caps {
            for pkt in &self.audio {
                if pkt.pts_ns >= base_pts {
                    let mut copy = pkt.clone();
                    copy.pts_ns = copy.pts_ns.saturating_sub(base_pts);
                    copy.dts_ns = if copy.dts_ns == u64::MAX {
                        u64::MAX
                    } else {
                        copy.dts_ns.saturating_sub(base_pts)
                    };
                    audio.push(copy);
                }
            }
            (!audio.is_empty()).then(|| acaps.clone())
        } else {
            None
        };

        Ok(ReplaySnapshot {
            video_caps,
            audio_caps,
            video,
            audio,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vp(sec: u64, keyframe: bool, size: usize) -> CompressedPacket {
        CompressedPacket {
            pts_ns: sec * NS_PER_SEC,
            dts_ns: sec * NS_PER_SEC,
            duration_ns: NS_PER_SEC,
            keyframe,
            header: false,
            data: vec![0xAA; size],
        }
    }

    fn ap(sec: u64, size: usize) -> CompressedPacket {
        CompressedPacket {
            pts_ns: sec * NS_PER_SEC,
            dts_ns: sec * NS_PER_SEC,
            duration_ns: NS_PER_SEC,
            keyframe: true,
            header: false,
            data: vec![0xBB; size],
        }
    }

    #[test]
    fn evicts_strictly_on_keyframe_boundaries_and_rebases_snapshot() {
        let mut ring = ReplayRingBuffer::new(10, 128);
        ring.set_video_caps("video/x-h265".into());
        ring.set_audio_caps("audio/mpeg".into());

        // Non-keyframe before first IDR is ignored
        ring.push_video(vp(0, false, 100));
        assert_eq!(ring.video_len(), 0);

        // Push 20 seconds of video with keyframes every 4 seconds (0, 4, 8, 12, 16)
        for sec in 0..20 {
            ring.push_video(vp(sec, sec % 4 == 0, 1024));
            ring.push_audio(ap(sec, 256));
        }

        // Oldest packet in ring must still be a keyframe
        assert!(ring.video.front().unwrap().keyframe);

        // Request last 6 seconds from latest_pts=19 -> target=13 -> keyframe at 12
        let snap = ring.snapshot(6).unwrap();
        assert_eq!(snap.video_caps, "video/x-h265");
        assert_eq!(snap.audio_caps.as_deref(), Some("audio/mpeg"));
        assert!(snap.video[0].keyframe);
        assert_eq!(snap.video[0].pts_ns, 0);
        assert_eq!(snap.video.last().unwrap().pts_ns, 7 * NS_PER_SEC);
        assert_eq!(snap.audio[0].pts_ns, 0);
        assert_eq!(snap.audio.last().unwrap().pts_ns, 7 * NS_PER_SEC);
    }

    #[test]
    fn respects_ram_budget_while_keeping_latest_gop() {
        let mut ring = ReplayRingBuffer::new(120, 64);
        ring.set_video_caps("video/x-h264".into());
        // Push 3 GOPs of 30 MB each -> exceeds 64 MB cap, must drop oldest GOP(s)
        ring.push_video(vp(0, true, 30 * 1024 * 1024));
        ring.push_video(vp(1, false, 5 * 1024 * 1024));
        ring.push_video(vp(2, true, 30 * 1024 * 1024));
        ring.push_video(vp(3, false, 5 * 1024 * 1024));
        ring.push_video(vp(4, true, 30 * 1024 * 1024));

        assert!(ring.video.front().unwrap().keyframe);
        assert!(ring.total_bytes() <= 64 * 1024 * 1024);
        assert_eq!(ring.video.back().unwrap().pts_ns, 4 * NS_PER_SEC);
    }
}
