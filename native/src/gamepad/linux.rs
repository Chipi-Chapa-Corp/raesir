use super::{GlyphFamily, HapticCue, PadButton, PadEvent, RawEvent, StickAxis, Translator};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use std::{
    collections::HashMap,
    ffi::CString,
    fs,
    mem::size_of,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc as std_mpsc,
    },
    time::Instant,
};

const EV_KEY: u16 = 0x01;
const EV_ABS: u16 = 0x03;
const EV_FF: u16 = 0x15;
const FF_RUMBLE: u16 = 0x50;

const BTN_SOUTH: u16 = 0x130;
const BTN_EAST: u16 = 0x131;
const BTN_NORTH: u16 = 0x133;
const BTN_WEST: u16 = 0x134;
const BTN_TL: u16 = 0x136;
const BTN_TR: u16 = 0x137;
const BTN_TL2: u16 = 0x138;
const BTN_TR2: u16 = 0x139;
const BTN_SELECT: u16 = 0x13a;
const BTN_START: u16 = 0x13b;
const BTN_MODE: u16 = 0x13c;
const BTN_DPAD_UP: u16 = 0x220;
const BTN_DPAD_DOWN: u16 = 0x221;
const BTN_DPAD_LEFT: u16 = 0x222;
const BTN_DPAD_RIGHT: u16 = 0x223;

const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;
const ABS_Z: u16 = 0x02;
const ABS_RX: u16 = 0x03;
const ABS_RY: u16 = 0x04;
const ABS_RZ: u16 = 0x05;
const ABS_HAT0X: u16 = 0x10;
const ABS_HAT0Y: u16 = 0x11;

const KEY_MAX_BYTES: usize = 96;
const FF_MAX_BYTES: usize = 16;
const LETTER_DRIVERS: [&str; 5] = ["xpad", "xpadneo", "xone", "hid-steam", "hid-microsoft"];

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FfTrigger {
    button: u16,
    interval: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FfReplay {
    length: u16,
    delay: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FfRumbleEffect {
    strong_magnitude: u16,
    weak_magnitude: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FfEffect {
    type_: u16,
    id: i16,
    direction: u16,
    trigger: FfTrigger,
    replay: FfReplay,
    _pad: u16,
    rumble: FfRumbleEffect,
    _rest: [u8; 28],
}

impl Default for FfEffect {
    fn default() -> Self {
        Self {
            type_: FF_RUMBLE,
            id: -1,
            direction: 0,
            trigger: FfTrigger::default(),
            replay: FfReplay::default(),
            _pad: 0,
            rumble: FfRumbleEffect::default(),
            _rest: [0; 28],
        }
    }
}

const fn ioc_write(ty: u8, nr: u8, size: usize) -> libc::Ioctl {
    ((1_u64 << 30) | ((size as u64) << 16) | ((ty as u64) << 8) | (nr as u64)) as libc::Ioctl
}

const EVIOCSFF: libc::Ioctl = ioc_write(b'E', 0x80, size_of::<FfEffect>());

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct InputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct InputAbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

const fn ioc_read(ty: u8, nr: u8, size: usize) -> libc::Ioctl {
    ((2_u64 << 30) | ((size as u64) << 16) | ((ty as u64) << 8) | (nr as u64)) as libc::Ioctl
}

const EVIOCGID: libc::Ioctl = ioc_read(b'E', 0x02, size_of::<InputId>());

const fn eviocgname(len: usize) -> libc::Ioctl {
    ioc_read(b'E', 0x06, len)
}

const fn eviocgbit(ev: u8, len: usize) -> libc::Ioctl {
    ioc_read(b'E', 0x20 + ev, len)
}

const fn eviocgabs(abs: u8) -> libc::Ioctl {
    ioc_read(b'E', 0x40 + abs, size_of::<InputAbsInfo>())
}

struct Device {
    fd: libc::c_int,
    path: PathBuf,
    name: String,
    family: GlyphFamily,
    swap_north_west: bool,
    ff_rumble: bool,
    ff_id: i16,
    axes: HashMap<u16, InputAbsInfo>,
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            libc::close(self.fd);
        }
    }
}

pub(crate) struct Source {
    stop: Arc<AtomicBool>,
    wake_write: libc::c_int,
    haptic_tx: std_mpsc::SyncSender<HapticCue>,
}

impl Source {
    pub fn set_paused(&self, _paused: bool) {}

    pub fn rumble(&self, cue: HapticCue) {
        if self.haptic_tx.try_send(cue).is_ok() {
            let byte: u8 = 2;
            unsafe {
                libc::write(self.wake_write, (&raw const byte).cast(), 1);
            }
        }
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let byte: u8 = 1;
        unsafe {
            libc::write(self.wake_write, (&raw const byte).cast(), 1);
            libc::close(self.wake_write);
        }
    }
}

pub(crate) fn start() -> Option<(Source, UnboundedReceiver<PadEvent>)> {
    let mut pipe_fds = [0 as libc::c_int; 2];
    if unsafe { libc::pipe2(pipe_fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
        return None;
    }
    let (wake_read, wake_write) = (pipe_fds[0], pipe_fds[1]);
    let (tx, rx) = unbounded();
    let (haptic_tx, haptic_rx) = std_mpsc::sync_channel(8);
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    if std::thread::Builder::new()
        .name("raesir-gamepad".into())
        .spawn(move || run(tx, haptic_rx, flag, wake_read))
        .is_err()
    {
        unsafe {
            libc::close(wake_read);
            libc::close(wake_write);
        }
        return None;
    }
    Some((
        Source {
            stop,
            wake_write,
            haptic_tx,
        },
        rx,
    ))
}

fn bit_is_set(bytes: &[u8], bit: usize) -> bool {
    bytes
        .get(bit / 8)
        .is_some_and(|byte| (byte & (1 << (bit % 8))) != 0)
}

fn driver_of(root: &Path, vendor: u16, product: u16) -> Option<String> {
    fs::read_dir(root).ok()?.flatten().find_map(|entry| {
        let dev = entry.path().join("device");
        let id = |file: &str| {
            fs::read_to_string(dev.join("id").join(file))
                .ok()
                .and_then(|s| u16::from_str_radix(s.trim(), 16).ok())
        };
        if id("vendor") != Some(vendor) || id("product") != Some(product) {
            return None;
        }
        let driver = fs::read_link(dev.join("device").join("driver")).ok()?;
        Some(driver.file_name()?.to_string_lossy().into_owned())
    })
}

fn should_swap_north_west(family: GlyphFamily, driver: Option<&str>) -> bool {
    if driver.is_some_and(|d| LETTER_DRIVERS.contains(&d)) {
        return true;
    }
    matches!(family, GlyphFamily::SteamDeck | GlyphFamily::Xbox)
}

fn open_gamepad(path: &Path) -> Option<Device> {
    let cpath = CString::new(path.as_os_str().as_bytes()).ok()?;
    let (fd, writable) = {
        let rw = unsafe {
            libc::open(
                cpath.as_ptr(),
                libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC,
            )
        };
        if rw >= 0 {
            (rw, true)
        } else {
            let ro = unsafe {
                libc::open(
                    cpath.as_ptr(),
                    libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC,
                )
            };
            (ro, false)
        }
    };
    if fd < 0 {
        return None;
    }
    let mut key_bits = [0u8; KEY_MAX_BYTES];
    let ok = unsafe { libc::ioctl(fd, eviocgbit(EV_KEY as u8, key_bits.len()), key_bits.as_mut_ptr()) } >= 0;
    if !ok || !bit_is_set(&key_bits, BTN_SOUTH as usize) {
        unsafe {
            libc::close(fd);
        }
        return None;
    }
    let mut ff_rumble = false;
    if writable {
        let mut ff_bits = [0u8; FF_MAX_BYTES];
        if unsafe { libc::ioctl(fd, eviocgbit(EV_FF as u8, ff_bits.len()), ff_bits.as_mut_ptr()) } >= 0 {
            ff_rumble = bit_is_set(&ff_bits, FF_RUMBLE as usize);
        }
    }
    let mut name_buf = [0u8; 256];
    let name_len =
        unsafe { libc::ioctl(fd, eviocgname(name_buf.len()), name_buf.as_mut_ptr()) };
    let name = if name_len > 0 {
        let end = name_buf
            .iter()
            .position(|&b| b == 0)
            .unwrap_or((name_len as usize).min(name_buf.len()));
        String::from_utf8_lossy(&name_buf[..end]).trim().to_owned()
    } else {
        "Gamepad".to_owned()
    };
    let mut id = InputId::default();
    let has_id = unsafe { libc::ioctl(fd, EVIOCGID, &raw mut id) } >= 0;
    let vendor = has_id.then_some(id.vendor);
    let family = GlyphFamily::detect(&name, vendor);
    let driver = has_id
        .then(|| driver_of(Path::new("/sys/class/input"), id.vendor, id.product))
        .flatten();
    let swap_north_west = should_swap_north_west(family, driver.as_deref());
    let mut axes = HashMap::new();
    for code in [ABS_X, ABS_Y, ABS_Z, ABS_RX, ABS_RY, ABS_RZ, ABS_HAT0X, ABS_HAT0Y] {
        let mut info = InputAbsInfo::default();
        if unsafe { libc::ioctl(fd, eviocgabs(code as u8), &raw mut info) } >= 0
            && info.maximum > info.minimum
        {
            axes.insert(code, info);
        }
    }
    Some(Device {
        fd,
        path: path.to_path_buf(),
        name,
        family,
        swap_north_west,
        ff_rumble,
        ff_id: -1,
        axes,
    })
}

fn haptic_params(cue: HapticCue) -> (u16, u16, u16) {
    match cue {
        HapticCue::Tick => (0x0000, 0x2600, 18),
        HapticCue::Confirm => (0x1800, 0x4800, 28),
        HapticCue::Back => (0x1400, 0x2a00, 24),
        HapticCue::Tab => (0x2400, 0x4200, 32),
        HapticCue::Open => (0x2000, 0x3800, 28),
        HapticCue::Boundary => (0x3800, 0x2000, 40),
    }
}

fn play_rumble(devices: &mut [Device], cue: HapticCue) {
    let (strong, weak, length_ms) = haptic_params(cue);
    for dev in devices.iter_mut() {
        if !dev.ff_rumble {
            continue;
        }
        let mut effect = FfEffect {
            type_: FF_RUMBLE,
            id: dev.ff_id,
            replay: FfReplay {
                length: length_ms,
                delay: 0,
            },
            rumble: FfRumbleEffect {
                strong_magnitude: strong,
                weak_magnitude: weak,
            },
            ..Default::default()
        };
        if unsafe { libc::ioctl(dev.fd, EVIOCSFF, &raw mut effect) } >= 0 {
            dev.ff_id = effect.id;
            let mut play: libc::input_event = unsafe { std::mem::zeroed() };
            play.type_ = EV_FF;
            play.code = effect.id as u16;
            play.value = 1;
            let _ = unsafe {
                libc::write(
                    dev.fd,
                    (&raw const play).cast(),
                    size_of::<libc::input_event>(),
                )
            };
        }
    }
}

fn scan_devices(devices: &mut Vec<Device>, plugged: bool, tx: &UnboundedSender<PadEvent>, tr: &mut Translator) {
    let Ok(entries) = fs::read_dir("/dev/input") else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("event"))
        })
        .collect();
    paths.sort();
    for path in paths {
        if devices.iter().any(|d| d.path == path) {
            continue;
        }
        if let Some(dev) = open_gamepad(&path) {
            let ev = RawEvent::Connected {
                name: dev.name.clone(),
                family: dev.family,
                plugged,
            };
            if let Some(msg) = tr.event(ev, Instant::now()) {
                let _ = tx.unbounded_send(msg);
            }
            devices.push(dev);
        }
    }
}

fn normalize_stick(value: i32, info: InputAbsInfo, invert: bool) -> f32 {
    let span = (info.maximum - info.minimum) as f32;
    if span <= 0. {
        return 0.;
    }
    let norm = (((value - info.minimum) as f32 / span) * 2. - 1.).clamp(-1., 1.);
    if invert { -norm } else { norm }
}

fn normalize_trigger(value: i32, info: InputAbsInfo) -> f32 {
    let span = (info.maximum - info.minimum) as f32;
    if span <= 0. {
        return 0.;
    }
    ((value - info.minimum) as f32 / span).clamp(0., 1.)
}

fn map_button(code: u16, swap_north_west: bool) -> Option<PadButton> {
    let button = match code {
        BTN_SOUTH => PadButton::South,
        BTN_EAST => PadButton::East,
        BTN_NORTH => PadButton::North,
        BTN_WEST => PadButton::West,
        BTN_TL => PadButton::LB,
        BTN_TR => PadButton::RB,
        BTN_TL2 => PadButton::LT,
        BTN_TR2 => PadButton::RT,
        BTN_SELECT => PadButton::Select,
        BTN_START => PadButton::Start,
        BTN_MODE => PadButton::Guide,
        BTN_DPAD_UP => PadButton::Up,
        BTN_DPAD_DOWN => PadButton::Down,
        BTN_DPAD_LEFT => PadButton::Left,
        BTN_DPAD_RIGHT => PadButton::Right,
        _ => return None,
    };
    Some(match (button, swap_north_west) {
        (PadButton::North, true) => PadButton::West,
        (PadButton::West, true) => PadButton::North,
        _ => button,
    })
}

fn map_input_event(dev: &Device, ev: &libc::input_event) -> Option<RawEvent> {
    match ev.type_ {
        EV_KEY => {
            if ev.value == 2 {
                return None;
            }
            let button = map_button(ev.code, dev.swap_north_west)?;
            Some(RawEvent::Button(button, ev.value != 0))
        }
        EV_ABS => match ev.code {
            ABS_X => {
                let info = *dev.axes.get(&ABS_X)?;
                Some(RawEvent::Axis(StickAxis::LeftX, normalize_stick(ev.value, info, false)))
            }
            ABS_Y => {
                let info = *dev.axes.get(&ABS_Y)?;
                Some(RawEvent::Axis(StickAxis::LeftY, normalize_stick(ev.value, info, true)))
            }
            ABS_RX => {
                let info = *dev.axes.get(&ABS_RX)?;
                Some(RawEvent::Axis(StickAxis::RightX, normalize_stick(ev.value, info, false)))
            }
            ABS_RY => {
                let info = *dev.axes.get(&ABS_RY)?;
                Some(RawEvent::Axis(StickAxis::RightY, normalize_stick(ev.value, info, true)))
            }
            ABS_Z => {
                let info = *dev.axes.get(&ABS_Z)?;
                Some(RawEvent::Trigger {
                    right: false,
                    value: normalize_trigger(ev.value, info),
                })
            }
            ABS_RZ => {
                let info = *dev.axes.get(&ABS_RZ)?;
                Some(RawEvent::Trigger {
                    right: true,
                    value: normalize_trigger(ev.value, info),
                })
            }
            ABS_HAT0X => Some(RawEvent::Axis(StickAxis::DPadX, (ev.value as f32).clamp(-1., 1.))),
            ABS_HAT0Y => Some(RawEvent::Axis(StickAxis::DPadY, -(ev.value as f32).clamp(-1., 1.))),
            _ => None,
        },
        _ => None,
    }
}

fn setup_inotify() -> Option<libc::c_int> {
    let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    let dir = CString::new("/dev/input").ok()?;
    let mask = libc::IN_CREATE | libc::IN_DELETE | libc::IN_ATTRIB;
    if unsafe { libc::inotify_add_watch(fd, dir.as_ptr(), mask) } < 0 {
        unsafe {
            libc::close(fd);
        }
        return None;
    }
    Some(fd)
}

fn drain_fd(fd: libc::c_int) {
    let mut buf = [0u8; 512];
    loop {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n <= 0 {
            break;
        }
    }
}

fn run(
    tx: UnboundedSender<PadEvent>,
    haptic_rx: std_mpsc::Receiver<HapticCue>,
    stop: Arc<AtomicBool>,
    wake_read: libc::c_int,
) {
    let inotify_fd = setup_inotify();
    let mut devices = Vec::new();
    let mut tr = Translator::default();
    scan_devices(&mut devices, false, &tx, &mut tr);

    let mut pollfds = Vec::new();
    let mut events = [unsafe { std::mem::zeroed::<libc::input_event>() }; 32];

    while !stop.load(Ordering::Relaxed) {
        pollfds.clear();
        pollfds.push(libc::pollfd {
            fd: wake_read,
            events: libc::POLLIN,
            revents: 0,
        });
        if let Some(ifd) = inotify_fd {
            pollfds.push(libc::pollfd {
                fd: ifd,
                events: libc::POLLIN,
                revents: 0,
            });
        }
        let dev_start = pollfds.len();
        for dev in &devices {
            pollfds.push(libc::pollfd {
                fd: dev.fd,
                events: libc::POLLIN,
                revents: 0,
            });
        }

        let timeout_ms = match tr.wait(Instant::now()) {
            Some(wait) => wait.as_millis().min(i32::MAX as u128) as libc::c_int,
            None => -1,
        };
        let ready = unsafe {
            libc::poll(pollfds.as_mut_ptr(), pollfds.len() as libc::nfds_t, timeout_ms)
        };
        if ready < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            break;
        }
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if pollfds[0].revents & libc::POLLIN != 0 {
            drain_fd(wake_read);
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let mut latest_cue = None;
            while let Ok(cue) = haptic_rx.try_recv() {
                latest_cue = Some(cue);
            }
            if let Some(cue) = latest_cue {
                play_rumble(&mut devices, cue);
            }
        }

        let mut rescan = false;
        if let Some(ifd) = inotify_fd
            && pollfds[1].revents & libc::POLLIN != 0
        {
            drain_fd(ifd);
            rescan = true;
        }

        let mut removed = Vec::new();
        for (idx, pfd) in pollfds[dev_start..].iter().enumerate() {
            if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                removed.push(idx);
                continue;
            }
            if pfd.revents & libc::POLLIN == 0 {
                continue;
            }
            let dev = &devices[idx];
            loop {
                let bytes = unsafe {
                    libc::read(
                        dev.fd,
                        events.as_mut_ptr().cast(),
                        size_of::<libc::input_event>() * events.len(),
                    )
                };
                if bytes < 0 {
                    let err = std::io::Error::last_os_error().raw_os_error();
                    if err == Some(libc::EAGAIN) || err == Some(libc::EWOULDBLOCK) {
                        break;
                    }
                    removed.push(idx);
                    break;
                }
                if bytes == 0 {
                    removed.push(idx);
                    break;
                }
                let count = bytes as usize / size_of::<libc::input_event>();
                let now = Instant::now();
                for ev in &events[..count] {
                    if let Some(raw) = map_input_event(dev, ev)
                        && let Some(msg) = tr.event(raw, now)
                        && tx.unbounded_send(msg).is_err()
                    {
                        stop.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            }
        }

        if !removed.is_empty() {
            removed.sort_unstable();
            removed.dedup();
            for idx in removed.into_iter().rev() {
                devices.remove(idx);
            }
            let remaining = devices
                .first()
                .map(|d| (d.name.clone(), d.family));
            if let Some(msg) = tr.event(RawEvent::Disconnected { remaining }, Instant::now()) {
                let _ = tx.unbounded_send(msg);
            }
        }

        if rescan {
            scan_devices(&mut devices, true, &tx, &mut tr);
        }

        if let Some(msg) = tr.tick(Instant::now())
            && tx.unbounded_send(msg).is_err()
        {
            break;
        }
    }

    if let Some(ifd) = inotify_fd {
        unsafe {
            libc::close(ifd);
        }
    }
    unsafe {
        libc::close(wake_read);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_sticks_and_triggers_from_absinfo() {
        let stick = InputAbsInfo {
            minimum: -32768,
            maximum: 32767,
            ..Default::default()
        };
        assert!((normalize_stick(0, stick, false)).abs() < 0.01);
        assert!((normalize_stick(32767, stick, false) - 1.0).abs() < 0.01);
        assert!((normalize_stick(-32768, stick, true) - 1.0).abs() < 0.01);
        assert!((normalize_stick(32767, stick, true) + 1.0).abs() < 0.01);

        let trigger = InputAbsInfo {
            minimum: 0,
            maximum: 255,
            ..Default::default()
        };
        assert_eq!(normalize_trigger(0, trigger), 0.0);
        assert_eq!(normalize_trigger(255, trigger), 1.0);
        assert!((normalize_trigger(128, trigger) - 0.5).abs() < 0.01);
    }

    #[test]
    fn maps_buttons_and_fixes_xpad_north_west_swap() {
        assert_eq!(map_button(BTN_SOUTH, false), Some(PadButton::South));
        assert_eq!(map_button(BTN_NORTH, false), Some(PadButton::North));
        assert_eq!(map_button(BTN_WEST, false), Some(PadButton::West));
        assert_eq!(map_button(BTN_NORTH, true), Some(PadButton::West));
        assert_eq!(map_button(BTN_WEST, true), Some(PadButton::North));
        assert_eq!(map_button(BTN_DPAD_UP, false), Some(PadButton::Up));
        assert_eq!(map_button(BTN_MODE, false), Some(PadButton::Guide));
        assert_eq!(map_button(0x999, false), None);
    }

    #[test]
    fn resolves_sysfs_driver_for_vendor_product() {
        let root = tempfile::tempdir().unwrap();
        let drivers = root.path().join("drivers");
        fs::create_dir_all(drivers.join("xpad")).unwrap();
        let dev = root.path().join("class/event7/device");
        fs::create_dir_all(dev.join("id")).unwrap();
        fs::write(dev.join("id/vendor"), "3537\n").unwrap();
        fs::write(dev.join("id/product"), "1010\n").unwrap();
        fs::create_dir_all(dev.join("device")).unwrap();
        std::os::unix::fs::symlink(drivers.join("xpad"), dev.join("device/driver")).unwrap();
        assert_eq!(
            driver_of(&root.path().join("class"), 0x3537, 0x1010).as_deref(),
            Some("xpad")
        );
        assert_eq!(driver_of(&root.path().join("class"), 0x045e, 0x028e), None);
    }

    #[test]
    fn swaps_north_west_for_steam_deck_and_xbox_but_not_sony_or_nintendo() {
        assert!(should_swap_north_west(GlyphFamily::SteamDeck, None));
        assert!(should_swap_north_west(GlyphFamily::Xbox, None));
        assert!(should_swap_north_west(GlyphFamily::Xbox, Some("xpad")));
        assert!(should_swap_north_west(GlyphFamily::SteamDeck, Some("hid-steam")));
        assert!(!should_swap_north_west(GlyphFamily::PlayStation, Some("hid-playstation")));
        assert!(!should_swap_north_west(GlyphFamily::Nintendo, Some("hid-nintendo")));
        assert_eq!(size_of::<FfEffect>(), 48);
    }
}
