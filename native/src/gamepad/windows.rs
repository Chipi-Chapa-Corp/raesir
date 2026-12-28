use super::{GlyphFamily, HapticCue, PadButton, PadEvent, RawEvent, StickAxis, Translator};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const ACTIVE_POLL: Duration = Duration::from_millis(16);
const IDLE_POLL: Duration = Duration::from_millis(250);
const ERROR_SUCCESS: u32 = 0;

const XINPUT_BUTTONS: [(u16, PadButton); 13] = [
    (0x0001, PadButton::Up),
    (0x0002, PadButton::Down),
    (0x0004, PadButton::Left),
    (0x0008, PadButton::Right),
    (0x0010, PadButton::Start),
    (0x0020, PadButton::Select),
    (0x0100, PadButton::LB),
    (0x0200, PadButton::RB),
    (0x1000, PadButton::South),
    (0x2000, PadButton::East),
    (0x4000, PadButton::West),
    (0x8000, PadButton::North),
    (0x0400, PadButton::Guide),
];

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct XInputGamepad {
    buttons: u16,
    left_trigger: u8,
    right_trigger: u8,
    thumb_lx: i16,
    thumb_ly: i16,
    thumb_rx: i16,
    thumb_ry: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XInputState {
    packet_number: u32,
    gamepad: XInputGamepad,
}

type XInputGetStateFn = unsafe extern "system" fn(u32, *mut XInputState) -> u32;

struct Control {
    stop: AtomicBool,
    paused: Mutex<bool>,
    changed: Condvar,
}

pub(crate) struct Source {
    control: Arc<Control>,
}

impl Source {
    pub fn set_paused(&self, paused: bool) {
        let mut guard = self.control.paused.lock().unwrap_or_else(|e| e.into_inner());
        if *guard != paused {
            *guard = paused;
            self.control.changed.notify_all();
        }
    }

    pub fn rumble(&self, _cue: HapticCue) {}
}

impl Drop for Source {
    fn drop(&mut self) {
        self.control.stop.store(true, Ordering::Relaxed);
        self.control.changed.notify_all();
    }
}

pub(crate) fn start() -> Option<(Source, UnboundedReceiver<PadEvent>)> {
    let (tx, rx) = unbounded();
    let control = Arc::new(Control {
        stop: AtomicBool::new(false),
        paused: Mutex::new(false),
        changed: Condvar::new(),
    });
    let worker = control.clone();
    std::thread::Builder::new()
        .name("raesir-gamepad".into())
        .spawn(move || run(tx, worker))
        .ok()?;
    Some((Source { control }, rx))
}

fn load_xinput() -> Option<(libloading::Library, XInputGetStateFn)> {
    for name in ["xinput1_4.dll", "xinput1_3.dll", "xinput9_1_0.dll"] {
        let Ok(lib) = (unsafe { libloading::Library::new(name) }) else {
            continue;
        };
        let symbol = unsafe { lib.get::<XInputGetStateFn>(b"XInputGetState\0") };
        if let Ok(func) = symbol {
            let get_state = *func;
            return Some((lib, get_state));
        }
    }
    None
}

fn norm_axis(value: i16) -> f32 {
    if value < 0 {
        (value as f32 / 32768.).clamp(-1., 1.)
    } else {
        (value as f32 / 32767.).clamp(-1., 1.)
    }
}

fn diff_gamepad(prev: XInputGamepad, next: XInputGamepad, out: &mut Vec<RawEvent>) {
    let changed = prev.buttons ^ next.buttons;
    if changed != 0 {
        for (mask, button) in XINPUT_BUTTONS {
            if changed & mask != 0 {
                out.push(RawEvent::Button(button, next.buttons & mask != 0));
            }
        }
    }
    if prev.thumb_lx != next.thumb_lx {
        out.push(RawEvent::Axis(StickAxis::LeftX, norm_axis(next.thumb_lx)));
    }
    if prev.thumb_ly != next.thumb_ly {
        out.push(RawEvent::Axis(StickAxis::LeftY, norm_axis(next.thumb_ly)));
    }
    if prev.thumb_rx != next.thumb_rx {
        out.push(RawEvent::Axis(StickAxis::RightX, norm_axis(next.thumb_rx)));
    }
    if prev.thumb_ry != next.thumb_ry {
        out.push(RawEvent::Axis(StickAxis::RightY, norm_axis(next.thumb_ry)));
    }
    if prev.left_trigger != next.left_trigger {
        out.push(RawEvent::Trigger {
            right: false,
            value: next.left_trigger as f32 / 255.,
        });
    }
    if prev.right_trigger != next.right_trigger {
        out.push(RawEvent::Trigger {
            right: true,
            value: next.right_trigger as f32 / 255.,
        });
    }
}

fn run(tx: UnboundedSender<PadEvent>, control: Arc<Control>) {
    let Some((_lib, get_state)) = load_xinput() else {
        return;
    };
    let mut tr = Translator::default();
    let mut slots: [Option<XInputGamepad>; 4] = [None; 4];
    let mut raw_events = Vec::new();
    let mut first_scan = true;

    while !control.stop.load(Ordering::Relaxed) {
        {
            let mut paused = control.paused.lock().unwrap_or_else(|e| e.into_inner());
            while *paused && !control.stop.load(Ordering::Relaxed) {
                paused = control.changed.wait(paused).unwrap_or_else(|e| e.into_inner());
            }
        }
        if control.stop.load(Ordering::Relaxed) {
            break;
        }
        raw_events.clear();
        let mut any_connected = false;
        for (slot_idx, slot) in slots.iter_mut().enumerate() {
            let mut state = XInputState::default();
            let ok = unsafe { get_state(slot_idx as u32, &raw mut state) } == ERROR_SUCCESS;
            if ok {
                any_connected = true;
                match slot {
                    Some(prev) => {
                        if *prev != state.gamepad {
                            diff_gamepad(*prev, state.gamepad, &mut raw_events);
                            *prev = state.gamepad;
                        }
                    }
                    None => {
                        *slot = Some(state.gamepad);
                        raw_events.push(RawEvent::Connected {
                            name: format!("Xbox Controller {}", slot_idx + 1),
                            family: GlyphFamily::Xbox,
                            plugged: !first_scan,
                        });
                    }
                }
            } else if slot.take().is_some() {
                raw_events.push(RawEvent::Disconnected { remaining: None });
            }
        }
        first_scan = false;
        let now = Instant::now();
        for raw in raw_events.drain(..) {
            if let Some(msg) = tr.event(raw, now)
                && tx.unbounded_send(msg).is_err()
            {
                return;
            }
        }
        if let Some(msg) = tr.tick(now)
            && tx.unbounded_send(msg).is_err()
        {
            return;
        }
        let base = if any_connected { ACTIVE_POLL } else { IDLE_POLL };
        let wait = tr.wait(now).map_or(base, |w| w.min(base));
        let paused = control.paused.lock().unwrap_or_else(|e| e.into_inner());
        let _ = control.changed.wait_timeout(paused, wait);
    }
}
