use super::state::{GamepadButton, GrabAction, InputOptions, OverlayEvent, OverlayInputCore};
use std::{
    path::Path,
    sync::mpsc::{Sender, channel},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControllerBattery {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectedController {
    pub id: String,
    pub name: String,
    pub battery: Option<ControllerBattery>,
}

pub fn read_batteries() -> Vec<ConnectedController> {
    #[cfg(target_os = "linux")]
    {
        linux::read_batteries(Path::new("/sys/class/power_supply"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

pub fn parse_supply_dir(dir: &Path) -> Option<ControllerBattery> {
    let percent = std::fs::read_to_string(dir.join("capacity"))
        .ok()
        .and_then(|s| s.trim().parse::<u8>().ok())
        .map(|p| p.min(100))
        .or_else(|| {
            let level = std::fs::read_to_string(dir.join("capacity_level")).ok()?;
            match level.trim().to_ascii_lowercase().as_str() {
                "full" => Some(100),
                "high" => Some(75),
                "normal" => Some(50),
                "low" => Some(20),
                "critical" => Some(5),
                _ => None,
            }
        })?;
    let status = std::fs::read_to_string(dir.join("status"))
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let charging = matches!(status.as_str(), "charging" | "full");
    Some(ControllerBattery { percent, charging })
}

pub fn is_controller_supply_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("controller")
        || lower.contains("dualshock")
        || lower.contains("dualsense")
        || lower.contains("playstation")
        || lower.contains("ps-")
        || lower.contains("sony")
        || lower.contains("nintendo")
        || lower.contains("switch")
        || lower.contains("joycon")
        || lower.contains("xpad")
        || lower.contains("xbox")
        || lower.contains("hid-")
        || lower.contains("gamepad")
}

#[allow(dead_code)]
enum WatcherCmd {
    Open,
    Close,
    Options(InputOptions),
    Stop,
}

pub struct InputWatcher {
    tx: Sender<WatcherCmd>,
}

impl InputWatcher {
    pub fn start(
        options: InputOptions,
        on_event: impl FnMut(OverlayEvent) + Send + 'static,
    ) -> std::io::Result<Self> {
        let (tx, rx) = channel();
        #[cfg(target_os = "linux")]
        {
            std::thread::Builder::new()
                .name("raesir-overlay-input".into())
                .spawn(move || linux::run_watcher(options, rx, on_event))?;
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (options, rx, on_event);
        }
        Ok(Self { tx })
    }

    pub fn notify_open(&self) {
        let _ = self.tx.send(WatcherCmd::Open);
    }

    pub fn notify_close(&self) {
        let _ = self.tx.send(WatcherCmd::Close);
    }

    pub fn set_options(&self, options: InputOptions) {
        let _ = self.tx.send(WatcherCmd::Options(options));
    }
}

impl Drop for InputWatcher {
    fn drop(&mut self) {
        let _ = self.tx.send(WatcherCmd::Stop);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::{
        collections::HashMap,
        ffi::CString,
        fs,
        os::fd::{AsRawFd, FromRawFd, OwnedFd},
        path::PathBuf,
        sync::mpsc::Receiver,
        time::{Duration, Instant},
    };

    const EV_KEY: u16 = 0x01;
    const EV_ABS: u16 = 0x03;
    const ABS_HAT0X: u16 = 0x10;
    const ABS_HAT0Y: u16 = 0x11;
    const BTN_SOUTH: u16 = 0x130;
    const BTN_EAST: u16 = 0x131;
    const BTN_NORTH: u16 = 0x133;
    const BTN_WEST: u16 = 0x134;
    const BTN_TL: u16 = 0x136;
    const BTN_TR: u16 = 0x137;
    const BTN_SELECT: u16 = 0x13a;
    const BTN_START: u16 = 0x13b;
    const BTN_MODE: u16 = 0x13c;
    const BTN_DPAD_UP: u16 = 0x220;
    const BTN_DPAD_DOWN: u16 = 0x221;
    const BTN_DPAD_LEFT: u16 = 0x222;
    const BTN_DPAD_RIGHT: u16 = 0x223;
    const EVIOCGRAB: libc::c_ulong = 0x4004_4590;
    const RESCAN: Duration = Duration::from_secs(2);

    fn eviocgbit(ev: u32, len: usize) -> libc::c_ulong {
        (2u64 << 30) | ((len as u64) << 16) | ((b'E' as u64) << 8) | (0x20 + u64::from(ev))
    }

    fn eviocgname(len: usize) -> libc::c_ulong {
        (2u64 << 30) | ((len as u64) << 16) | ((b'E' as u64) << 8) | 0x06
    }

    fn bit_set(bits: &[u8], code: u16) -> bool {
        let idx = usize::from(code) / 8;
        let bit = usize::from(code) % 8;
        bits.get(idx).is_some_and(|byte| (byte & (1 << bit)) != 0)
    }

    struct Pad {
        fd: OwnedFd,
        hat_x: i32,
        hat_y: i32,
    }

    pub fn read_batteries(power_supply_root: &Path) -> Vec<ConnectedController> {
        let Ok(entries) = fs::read_dir(power_supply_root) else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            let scope = fs::read_to_string(path.join("scope"))
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            if scope != "device" && !is_controller_supply_name(&name) {
                continue;
            }
            if !is_controller_supply_name(&name) && scope == "device" {
                let model = fs::read_to_string(path.join("model_name")).unwrap_or_default();
                if !is_controller_supply_name(&model) {
                    continue;
                }
            }
            if let Some(battery) = parse_supply_dir(&path) {
                let display_name = fs::read_to_string(path.join("model_name"))
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "Controller".into());
                found.push(ConnectedController {
                    id: name,
                    name: display_name,
                    battery: Some(battery),
                });
            }
        }
        found
    }

    fn open_gamepad(path: &Path) -> Option<Pad> {
        let cpath = CString::new(path.to_str()?).ok()?;
        let raw = unsafe { libc::open(cpath.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK) };
        if raw < 0 {
            return None;
        }
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        let mut key_bits = [0u8; 96];
        let rc = unsafe {
            libc::ioctl(
                fd.as_raw_fd(),
                eviocgbit(u32::from(EV_KEY), key_bits.len()) as _,
                key_bits.as_mut_ptr(),
            )
        };
        if rc < 0 {
            return None;
        }
        let has_gamepad_buttons =
            bit_set(&key_bits, BTN_SOUTH) && (bit_set(&key_bits, BTN_MODE) || bit_set(&key_bits, BTN_START));
        if !has_gamepad_buttons {
            return None;
        }
        let mut name_buf = [0u8; 128];
        let _ = unsafe {
            libc::ioctl(
                fd.as_raw_fd(),
                eviocgname(name_buf.len()) as _,
                name_buf.as_mut_ptr(),
            )
        };
        Some(Pad {
            fd,
            hat_x: 0,
            hat_y: 0,
        })
    }

    fn set_grab(pads: &HashMap<PathBuf, Pad>, grab: bool) {
        let arg: libc::c_int = i32::from(grab);
        for pad in pads.values() {
            unsafe {
                libc::ioctl(pad.fd.as_raw_fd(), EVIOCGRAB as _, arg);
            }
        }
    }

    fn scan_pads(pads: &mut HashMap<PathBuf, Pad>, grabbed: bool) {
        let Ok(entries) = fs::read_dir("/dev/input") else {
            return;
        };
        let mut present = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with("event") {
                continue;
            }
            let path = entry.path();
            present.push(path.clone());
            if !pads.contains_key(&path)
                && let Some(pad) = open_gamepad(&path)
            {
                if grabbed {
                    unsafe {
                        libc::ioctl(pad.fd.as_raw_fd(), EVIOCGRAB as _, 1 as libc::c_int);
                    }
                }
                pads.insert(path, pad);
            }
        }
        pads.retain(|path, _| present.contains(path));
    }

    fn map_key(code: u16) -> Option<GamepadButton> {
        match code {
            BTN_SOUTH => Some(GamepadButton::A),
            BTN_EAST => Some(GamepadButton::B),
            BTN_WEST => Some(GamepadButton::X),
            BTN_NORTH => Some(GamepadButton::Y),
            BTN_TL => Some(GamepadButton::LB),
            BTN_TR => Some(GamepadButton::RB),
            BTN_SELECT => Some(GamepadButton::Select),
            BTN_START => Some(GamepadButton::Start),
            BTN_MODE => Some(GamepadButton::Guide),
            BTN_DPAD_UP => Some(GamepadButton::Up),
            BTN_DPAD_DOWN => Some(GamepadButton::Down),
            BTN_DPAD_LEFT => Some(GamepadButton::Left),
            BTN_DPAD_RIGHT => Some(GamepadButton::Right),
            _ => None,
        }
    }

    pub fn run_watcher(
        options: InputOptions,
        rx: Receiver<WatcherCmd>,
        mut on_event: impl FnMut(OverlayEvent),
    ) {
        let mut core = OverlayInputCore::new(options);
        let mut pads: HashMap<PathBuf, Pad> = HashMap::new();
        let mut last_scan = Instant::now() - RESCAN;

        loop {
            while let Ok(cmd) = rx.try_recv() {
                match cmd {
                    WatcherCmd::Open => {
                        if core.force_open() == GrabAction::Grab {
                            set_grab(&pads, true);
                        }
                    }
                    WatcherCmd::Close => {
                        if core.force_close() == GrabAction::Release {
                            set_grab(&pads, false);
                        }
                    }
                    WatcherCmd::Options(opts) => core.set_options(opts),
                    WatcherCmd::Stop => {
                        set_grab(&pads, false);
                        return;
                    }
                }
            }

            if last_scan.elapsed() >= RESCAN {
                scan_pads(&mut pads, core.is_open());
                last_scan = Instant::now();
            }

            let mut pollfds: Vec<libc::pollfd> = pads
                .values()
                .map(|p| libc::pollfd {
                    fd: p.fd.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                })
                .collect();

            if pollfds.is_empty() {
                std::thread::sleep(Duration::from_millis(120));
                continue;
            }

            let rc = unsafe { libc::poll(pollfds.as_mut_ptr(), pollfds.len() as libc::nfds_t, 80) };
            if rc <= 0 {
                continue;
            }

            let mut disconnected = Vec::new();
            let mut emitted: Vec<OverlayEvent> = Vec::new();
            let mut grab_change = GrabAction::None;
            let paths: Vec<PathBuf> = pads.keys().cloned().collect();
            for path in paths {
                let Some(pad) = pads.get_mut(&path) else {
                    continue;
                };
                let mut ev: libc::input_event = unsafe { std::mem::zeroed() };
                loop {
                    let read = unsafe {
                        libc::read(
                            pad.fd.as_raw_fd(),
                            (&mut ev as *mut libc::input_event).cast(),
                            std::mem::size_of::<libc::input_event>(),
                        )
                    };
                    if read <= 0 {
                        let err = std::io::Error::last_os_error();
                        if err.kind() != std::io::ErrorKind::WouldBlock
                            && err.raw_os_error() != Some(libc::EAGAIN)
                            && read != 0
                        {
                            disconnected.push(path.clone());
                        }
                        break;
                    }
                    if read as usize != std::mem::size_of::<libc::input_event>() {
                        break;
                    }
                    let button_event = match ev.type_ {
                        EV_KEY if ev.value == 0 || ev.value == 1 => {
                            map_key(ev.code).map(|btn| (btn, ev.value == 1))
                        }
                        EV_ABS if ev.code == ABS_HAT0X => {
                            let prev = pad.hat_x;
                            pad.hat_x = ev.value;
                            if ev.value < 0 && prev >= 0 {
                                Some((GamepadButton::Left, true))
                            } else if ev.value > 0 && prev <= 0 {
                                Some((GamepadButton::Right, true))
                            } else {
                                None
                            }
                        }
                        EV_ABS if ev.code == ABS_HAT0Y => {
                            let prev = pad.hat_y;
                            pad.hat_y = ev.value;
                            if ev.value < 0 && prev >= 0 {
                                Some((GamepadButton::Up, true))
                            } else if ev.value > 0 && prev <= 0 {
                                Some((GamepadButton::Down, true))
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    if let Some((btn, pressed)) = button_event {
                        let (events, grab) = core.handle_button(btn, pressed);
                        if grab != GrabAction::None {
                            grab_change = grab;
                        }
                        emitted.extend(events);
                    }
                }
            }
            match grab_change {
                GrabAction::Grab => set_grab(&pads, true),
                GrabAction::Release => set_grab(&pads, false),
                GrabAction::None => {}
            }
            for event in emitted {
                on_event(event);
            }
            for path in disconnected {
                pads.remove(&path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sysfs_capacity_and_level_with_charging_status() {
        let dir = tempfile::tempdir().unwrap();
        let supply = dir.path().join("ps-controller-battery-aa");
        std::fs::create_dir_all(&supply).unwrap();
        std::fs::write(supply.join("capacity"), "78\n").unwrap();
        std::fs::write(supply.join("status"), "Discharging\n").unwrap();
        assert_eq!(
            parse_supply_dir(&supply),
            Some(ControllerBattery {
                percent: 78,
                charging: false,
            })
        );

        std::fs::remove_file(supply.join("capacity")).unwrap();
        std::fs::write(supply.join("capacity_level"), "Low\n").unwrap();
        std::fs::write(supply.join("status"), "Charging\n").unwrap();
        assert_eq!(
            parse_supply_dir(&supply),
            Some(ControllerBattery {
                percent: 20,
                charging: true,
            })
        );
        assert!(is_controller_supply_name("ps-controller-battery-aa"));
        assert!(!is_controller_supply_name("BAT0"));
    }
}
