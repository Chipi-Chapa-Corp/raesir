#[cfg(any(target_os = "linux", test))]
use std::f32::consts::TAU;
use std::sync::{LazyLock, mpsc::SyncSender};

#[cfg(any(target_os = "linux", test))]
const SAMPLE_RATE: u32 = 48_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiSound {
    Move,
    Confirm,
    Back,
    TabLeft,
    TabRight,
    Open,
    Close,
    Boundary,
}

#[cfg(target_os = "linux")]
impl UiSound {
    fn index(self) -> usize {
        match self {
            Self::Move => 0,
            Self::Confirm => 1,
            Self::Back => 2,
            Self::TabLeft => 3,
            Self::TabRight => 4,
            Self::Open => 5,
            Self::Close => 6,
            Self::Boundary => 7,
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn synth_tone(
    duration_ms: u32,
    f0: f32,
    f1: f32,
    gain: f32,
    harmonic: f32,
) -> Vec<i16> {
    let frames = ((SAMPLE_RATE as u64 * u64::from(duration_ms)) / 1000).max(1) as usize;
    let mut out = Vec::with_capacity(frames * 2);
    let mut phase = 0.0_f32;
    let mut phase2 = 0.0_f32;
    let attack = (frames as f32 * 0.12).max(24.0);
    for i in 0..frames {
        let t = i as f32 / frames as f32;
        let freq = f0 + (f1 - f0) * t;
        phase += TAU * freq / SAMPLE_RATE as f32;
        phase2 += TAU * (freq * 2.0) / SAMPLE_RATE as f32;
        let env_in = if (i as f32) < attack {
            0.5 - 0.5 * (std::f32::consts::PI * i as f32 / attack).cos()
        } else {
            1.0
        };
        let env_out = (1.0 - t).powf(2.1);
        let sample = (phase.sin() + harmonic * phase2.sin()) * gain * env_in * env_out;
        let s = (sample.clamp(-0.95, 0.95) * i16::MAX as f32) as i16;
        out.push(s);
        out.push(s);
    }
    out
}

#[cfg(any(target_os = "linux", test))]
fn synth_chime(
    ms1: u32,
    f1: f32,
    ms2: u32,
    f2: f32,
    gain: f32,
) -> Vec<i16> {
    let a = synth_tone(ms1, f1, f1 * 1.02, gain * 0.85, 0.14);
    let b = synth_tone(ms2, f2, f2 * 1.03, gain, 0.18);
    let overlap = (a.len() / 2).min(b.len());
    let mut out = Vec::with_capacity(a.len() + b.len() - overlap);
    out.extend_from_slice(&a);
    let start = a.len().saturating_sub(overlap);
    for (i, &sample) in b.iter().enumerate() {
        let idx = start + i;
        if idx < out.len() {
            out[idx] = out[idx].saturating_add(sample);
        } else {
            out.push(sample);
        }
    }
    out
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn build_bank() -> [Vec<i16>; 8] {
    [
        synth_tone(20, 560.0, 680.0, 0.16, 0.15),
        synth_chime(24, 520.0, 42, 780.0, 0.19),
        synth_chime(24, 540.0, 38, 370.0, 0.17),
        synth_chime(26, 620.0, 40, 480.0, 0.18),
        synth_chime(26, 480.0, 40, 660.0, 0.18),
        synth_chime(28, 420.0, 48, 630.0, 0.18),
        synth_chime(26, 580.0, 42, 390.0, 0.16),
        synth_tone(34, 155.0, 115.0, 0.22, 0.08),
    ]
}

static AUDIO_TX: LazyLock<Option<SyncSender<UiSound>>> = LazyLock::new(spawn_audio_thread);

pub fn play_ui_sound(sound: UiSound) {
    if let Some(tx) = AUDIO_TX.as_ref() {
        let _ = tx.try_send(sound);
    }
}

fn spawn_audio_thread() -> Option<SyncSender<UiSound>> {
    #[cfg(target_os = "linux")]
    {
        let (tx, rx) = std::sync::mpsc::sync_channel::<UiSound>(8);
        std::thread::Builder::new()
            .name("raesir-ui-audio".into())
            .spawn(move || linux_audio_loop(rx))
            .ok()?;
        Some(tx)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
fn linux_audio_loop(rx: std::sync::mpsc::Receiver<UiSound>) {
    use std::{
        ffi::{CString, c_char, c_int, c_void},
        time::{Duration, Instant},
    };

    #[repr(C)]
    struct PaSampleSpec {
        format: c_int,
        rate: u32,
        channels: u8,
    }

    #[repr(C)]
    struct PaBufferAttr {
        maxlength: u32,
        tlength: u32,
        prebuf: u32,
        minreq: u32,
        fragsize: u32,
    }

    const PA_STREAM_PLAYBACK: c_int = 1;
    const PA_SAMPLE_S16LE: c_int = 3;

    type PaSimpleNew = unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        c_int,
        *const c_char,
        *const c_char,
        *const PaSampleSpec,
        *const c_void,
        *const PaBufferAttr,
        *mut c_int,
    ) -> *mut c_void;
    type PaSimpleWrite =
        unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int;
    type PaSimpleFlush = unsafe extern "C" fn(*mut c_void, *mut c_int) -> c_int;
    type PaSimpleFree = unsafe extern "C" fn(*mut c_void);

    let Ok(lib) = (unsafe { libloading::Library::new("libpulse-simple.so.0") }) else {
        return;
    };
    let (pa_new, pa_write, pa_flush, pa_free) = unsafe {
        let Ok(pa_new) = lib.get::<PaSimpleNew>(b"pa_simple_new\0") else {
            return;
        };
        let Ok(pa_write) = lib.get::<PaSimpleWrite>(b"pa_simple_write\0") else {
            return;
        };
        let Ok(pa_flush) = lib.get::<PaSimpleFlush>(b"pa_simple_flush\0") else {
            return;
        };
        let Ok(pa_free) = lib.get::<PaSimpleFree>(b"pa_simple_free\0") else {
            return;
        };
        (*pa_new, *pa_write, *pa_flush, *pa_free)
    };

    let app_name = CString::new("Raesir").unwrap();
    let stream_name = CString::new("Console UI").unwrap();
    let spec = PaSampleSpec {
        format: PA_SAMPLE_S16LE,
        rate: SAMPLE_RATE,
        channels: 2,
    };
    let attr = PaBufferAttr {
        maxlength: u32::MAX,
        tlength: 4096,
        prebuf: u32::MAX,
        minreq: u32::MAX,
        fragsize: u32::MAX,
    };

    let bank = build_bank();
    let mut handle: *mut c_void = std::ptr::null_mut();
    let mut last_played = Instant::now() - Duration::from_secs(1);

    let open_stream = |pa_new: PaSimpleNew| -> *mut c_void {
        let mut err: c_int = 0;
        unsafe {
            pa_new(
                std::ptr::null(),
                app_name.as_ptr(),
                PA_STREAM_PLAYBACK,
                std::ptr::null(),
                stream_name.as_ptr(),
                &spec,
                std::ptr::null(),
                &attr,
                &mut err,
            )
        }
    };

    while let Ok(mut sound) = rx.recv() {
        while let Ok(newer) = rx.try_recv() {
            sound = newer;
        }
        let now = Instant::now();
        if sound == UiSound::Move && now.duration_since(last_played) < Duration::from_millis(22) {
            continue;
        }
        last_played = now;

        if handle.is_null() {
            handle = open_stream(pa_new);
            if handle.is_null() {
                continue;
            }
        }
        let samples = &bank[sound.index()];
        let mut err: c_int = 0;
        let rc = unsafe {
            pa_write(
                handle,
                samples.as_ptr().cast(),
                std::mem::size_of_val(samples),
                &mut err,
            )
        };
        if rc < 0 {
            unsafe {
                let _ = pa_flush(handle, &mut err);
                pa_free(handle);
            }
            handle = std::ptr::null_mut();
        }
    }

    if !handle.is_null() {
        let mut err: c_int = 0;
        unsafe {
            let _ = pa_flush(handle, &mut err);
            pa_free(handle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesized_sound_bank_is_bounded_and_click_free() {
        let bank = build_bank();
        for pcm in &bank {
            assert!(pcm.len() >= 1000);
            assert_eq!(pcm.len() % 2, 0);
            let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            assert!(peak > 500, "tone should be audible");
            assert!(peak < 20_000, "tone should stay subtle");
            assert_eq!(pcm[0], 0);
            assert!(pcm[pcm.len() - 1].abs() < 120);
        }
    }
}
