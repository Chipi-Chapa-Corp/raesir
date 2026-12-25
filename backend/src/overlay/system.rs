use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NetworkStatus {
    #[default]
    Offline,
    Wifi,
    Ethernet,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SystemStatus {
    pub battery_percent: Option<u8>,
    pub battery_charging: bool,
    pub network: NetworkStatus,
    pub wifi_connected: bool,
    pub bluetooth_powered: Option<bool>,
    pub airplane_mode: bool,
    pub brightness_percent: Option<u8>,
    pub clock_hhmm: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    Sleep,
    DesktopMode,
    Reboot,
    Shutdown,
}

impl PowerAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sleep => "Sleep",
            Self::DesktopMode => "Desktop Mode",
            Self::Reboot => "Reboot",
            Self::Shutdown => "Shut down",
        }
    }
}

pub fn read_system_status() -> SystemStatus {
    let clock_hhmm = local_clock_hhmm();
    #[cfg(target_os = "linux")]
    {
        let (battery_percent, battery_charging) =
            read_host_battery(Path::new("/sys/class/power_supply"))
                .map(|(p, c)| (Some(p), c))
                .unwrap_or((None, false));
        let network = read_network_status(Path::new("/sys/class/net"));
        let wifi_connected = network == NetworkStatus::Wifi;
        let brightness_percent = read_backlight_percent(Path::new("/sys/class/backlight"));
        let bluetooth_powered = read_bluetooth_powered(Path::new("/sys/class/rfkill"));
        let airplane_mode = read_airplane_mode(Path::new("/sys/class/rfkill"), network);
        SystemStatus {
            battery_percent,
            battery_charging,
            network,
            wifi_connected,
            bluetooth_powered,
            airplane_mode,
            brightness_percent,
            clock_hhmm,
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        SystemStatus {
            clock_hhmm,
            ..Default::default()
        }
    }
}

pub fn local_clock_hhmm() -> String {
    #[cfg(unix)]
    {
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if !libc::localtime_r(&now, &raw mut tm).is_null() {
                return format!("{:02}:{:02}", tm.tm_hour.clamp(0, 23), tm.tm_min.clamp(0, 59));
            }
        }
    }
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mins = (secs / 60) % (24 * 60);
    format!("{:02}:{:02}", mins / 60, mins % 60)
}

pub fn read_host_battery(power_supply_root: &Path) -> Option<(u8, bool)> {
    let entries = fs::read_dir(power_supply_root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let kind = fs::read_to_string(path.join("type"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if kind != "battery" {
            continue;
        }
        let scope = fs::read_to_string(path.join("scope"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if scope == "device" {
            continue;
        }
        let percent = fs::read_to_string(path.join("capacity"))
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .map(|p| p.min(100))?;
        let status = fs::read_to_string(path.join("status"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let charging = matches!(status.as_str(), "charging" | "full");
        return Some((percent, charging));
    }
    None
}

pub fn read_network_status(net_root: &Path) -> NetworkStatus {
    let Ok(entries) = fs::read_dir(net_root) else {
        return NetworkStatus::Offline;
    };
    let mut wired = false;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == "lo" {
            continue;
        }
        let up = fs::read_to_string(path.join("operstate"))
            .ok()
            .is_some_and(|s| s.trim() == "up");
        if !up {
            continue;
        }
        let is_wireless = path.join("wireless").is_dir() || name.starts_with("wl");
        if is_wireless {
            return NetworkStatus::Wifi;
        }
        let is_physical_wired = path.join("device").exists()
            || name.starts_with("en")
            || name.starts_with("eth")
            || name.starts_with("usb");
        if is_physical_wired {
            wired = true;
        }
    }
    if wired {
        NetworkStatus::Ethernet
    } else {
        NetworkStatus::Offline
    }
}

pub fn read_wifi_up(net_root: &Path) -> bool {
    read_network_status(net_root) == NetworkStatus::Wifi
}

pub fn read_bluetooth_powered(rfkill_root: &Path) -> Option<bool> {
    let entries = fs::read_dir(rfkill_root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        let kind = fs::read_to_string(path.join("type"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if kind != "bluetooth" {
            continue;
        }
        let soft = fs::read_to_string(path.join("soft"))
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(1);
        let hard = fs::read_to_string(path.join("hard"))
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(0);
        return Some(soft == 0 && hard == 0);
    }
    None
}

pub fn read_backlight_percent(backlight_root: &Path) -> Option<u8> {
    let dir = first_backlight_dir(backlight_root)?;
    let current = fs::read_to_string(dir.join("brightness"))
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    let max = fs::read_to_string(dir.join("max_brightness"))
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()?;
    if max == 0 {
        return None;
    }
    Some(((current * 100 + max / 2) / max).min(100) as u8)
}

fn first_backlight_dir(backlight_root: &Path) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = fs::read_dir(backlight_root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("brightness").is_file() && p.join("max_brightness").is_file())
        .collect();
    dirs.sort();
    dirs.into_iter().next()
}

pub fn step_brightness(delta: i8) -> Result<u8, String> {
    #[cfg(target_os = "linux")]
    {
        let root = Path::new("/sys/class/backlight");
        let current = read_backlight_percent(root).ok_or("No backlight device found")?;
        let next = (current as i16 + delta as i16).clamp(5, 100) as u8;
        set_brightness_percent(next)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = delta;
        Err("Brightness control is available on Linux".into())
    }
}

pub fn set_brightness_percent(percent: u8) -> Result<u8, String> {
    #[cfg(target_os = "linux")]
    {
        let clamped = percent.clamp(5, 100);
        if in_path("brightnessctl").is_some() {
            let out = Command::new("brightnessctl")
                .args(["set", &format!("{clamped}%")])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("brightnessctl failed: {e}"))?;
            if out.status.success() {
                return Ok(clamped);
            }
        }
        let dir = first_backlight_dir(Path::new("/sys/class/backlight"))
            .ok_or("No backlight device found")?;
        let max = fs::read_to_string(dir.join("max_brightness"))
            .map_err(|e| e.to_string())?
            .trim()
            .parse::<u64>()
            .map_err(|e| e.to_string())?;
        let raw = ((max * clamped as u64 + 50) / 100).max(1);
        fs::write(dir.join("brightness"), raw.to_string())
            .map_err(|e| format!("Could not adjust brightness (install brightnessctl): {e}"))?;
        Ok(clamped)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = percent;
        Err("Brightness control is available on Linux".into())
    }
}

pub fn read_airplane_mode(rfkill_root: &Path, network: NetworkStatus) -> bool {
    if network != NetworkStatus::Offline {
        return false;
    }
    let Ok(entries) = fs::read_dir(rfkill_root) else {
        return false;
    };
    let mut saw_radio = false;
    for entry in entries.flatten() {
        let path = entry.path();
        let kind = fs::read_to_string(path.join("type"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if !matches!(kind.as_str(), "wlan" | "bluetooth" | "wwan") {
            continue;
        }
        saw_radio = true;
        let soft = fs::read_to_string(path.join("soft"))
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(0);
        let hard = fs::read_to_string(path.join("hard"))
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .unwrap_or(0);
        if soft == 0 && hard == 0 {
            return false;
        }
    }
    saw_radio
}

pub fn toggle_airplane_mode(enable: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let mut any_ok = false;
        if in_path("rfkill").is_some() {
            let out = Command::new("rfkill")
                .args([if enable { "block" } else { "unblock" }, "all"])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("rfkill failed: {e}"))?;
            any_ok |= out.status.success();
        }
        if in_path("nmcli").is_some() {
            let out = Command::new("nmcli")
                .args(["networking", if enable { "off" } else { "on" }])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("nmcli failed: {e}"))?;
            any_ok |= out.status.success();
        }
        if any_ok {
            Ok(())
        } else {
            Err("Could not toggle airplane mode (install rfkill or nmcli)".into())
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = enable;
        Err("Airplane mode is available on Linux".into())
    }
}

pub fn toggle_offline_mode(offline: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if in_path("nmcli").is_some() {
            let out = Command::new("nmcli")
                .args(["networking", if offline { "off" } else { "on" }])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("nmcli failed: {e}"))?;
            if out.status.success() {
                return Ok(());
            }
        }
        toggle_wifi(!offline)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = offline;
        Err("Offline mode toggle is available on Linux".into())
    }
}

pub fn toggle_wifi(enable: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if in_path("nmcli").is_some() {
            let out = Command::new("nmcli")
                .args(["radio", "wifi", if enable { "on" } else { "off" }])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("nmcli failed: {e}"))?;
            if out.status.success() {
                return Ok(());
            }
        }
        if in_path("rfkill").is_some() {
            let out = Command::new("rfkill")
                .args([if enable { "unblock" } else { "block" }, "wifi"])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("rfkill failed: {e}"))?;
            if out.status.success() {
                return Ok(());
            }
        }
        Err("Could not toggle Wi-Fi (install nmcli or rfkill)".into())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = enable;
        Err("Wi-Fi toggle is available on Linux".into())
    }
}

pub fn toggle_bluetooth(enable: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if in_path("bluetoothctl").is_some() {
            let out = Command::new("bluetoothctl")
                .args(["power", if enable { "on" } else { "off" }])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("bluetoothctl failed: {e}"))?;
            if out.status.success() {
                return Ok(());
            }
        }
        if in_path("rfkill").is_some() {
            let out = Command::new("rfkill")
                .args([if enable { "unblock" } else { "block" }, "bluetooth"])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("rfkill failed: {e}"))?;
            if out.status.success() {
                return Ok(());
            }
        }
        Err("Could not toggle Bluetooth (install bluetoothctl or rfkill)".into())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = enable;
        Err("Bluetooth toggle is available on Linux".into())
    }
}

pub fn run_power_action(action: PowerAction) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let (program, args): (&str, &[&str]) = match action {
            PowerAction::Sleep => ("systemctl", &["suspend"]),
            PowerAction::DesktopMode => {
                if in_path("steamos-session-select").is_some() {
                    ("steamos-session-select", &["plasma"])
                } else {
                    let sid = std::env::var("XDG_SESSION_ID")
                        .map_err(|_| "No active graphical session to switch from")?;
                    let out = Command::new("loginctl")
                        .args(["terminate-session", &sid])
                        .stdin(Stdio::null())
                        .output()
                        .map_err(|e| format!("loginctl failed: {e}"))?;
                    if out.status.success() {
                        return Ok(());
                    }
                    return Err("Could not switch to Desktop Mode".into());
                }
            }
            PowerAction::Reboot => ("systemctl", &["reboot"]),
            PowerAction::Shutdown => ("systemctl", &["poweroff"]),
        };
        let out = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("{program} failed: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr);
            Err(format!("{} failed: {}", action.label(), stderr.trim()))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = action;
        Err("Power actions are available on Linux".into())
    }
}

#[cfg(target_os = "linux")]
fn in_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|dir| dir.join(name))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_host_battery_and_ignores_controller_device_supplies() {
        let dir = tempfile::tempdir().unwrap();
        let pad = dir.path().join("sony_controller_battery");
        fs::create_dir_all(&pad).unwrap();
        fs::write(pad.join("type"), "Battery\n").unwrap();
        fs::write(pad.join("scope"), "Device\n").unwrap();
        fs::write(pad.join("capacity"), "94\n").unwrap();
        fs::write(pad.join("status"), "Discharging\n").unwrap();

        assert_eq!(read_host_battery(dir.path()), None);

        let deck = dir.path().join("BAT1");
        fs::create_dir_all(&deck).unwrap();
        fs::write(deck.join("type"), "Battery\n").unwrap();
        fs::write(deck.join("capacity"), "82\n").unwrap();
        fs::write(deck.join("status"), "Charging\n").unwrap();

        assert_eq!(read_host_battery(dir.path()), Some((82, true)));
    }

    #[test]
    fn reads_backlight_wifi_and_bluetooth_sysfs_states() {
        let dir = tempfile::tempdir().unwrap();
        let bl = dir.path().join("amdgpu_bl0");
        fs::create_dir_all(&bl).unwrap();
        fs::write(bl.join("brightness"), "173\n").unwrap();
        fs::write(bl.join("max_brightness"), "255\n").unwrap();
        assert_eq!(read_backlight_percent(dir.path()), Some(68));

        let net = tempfile::tempdir().unwrap();
        assert_eq!(read_network_status(net.path()), NetworkStatus::Offline);
        let eth = net.path().join("eno1");
        fs::create_dir_all(&eth).unwrap();
        fs::write(eth.join("operstate"), "up\n").unwrap();
        assert_eq!(read_network_status(net.path()), NetworkStatus::Ethernet);
        let wlan = net.path().join("wlan0");
        fs::create_dir_all(wlan.join("wireless")).unwrap();
        fs::write(wlan.join("operstate"), "up\n").unwrap();
        assert_eq!(read_network_status(net.path()), NetworkStatus::Wifi);
        assert!(read_wifi_up(net.path()));

        let rf = tempfile::tempdir().unwrap();
        let bt = rf.path().join("rfkill0");
        fs::create_dir_all(&bt).unwrap();
        fs::write(bt.join("type"), "bluetooth\n").unwrap();
        fs::write(bt.join("soft"), "0\n").unwrap();
        fs::write(bt.join("hard"), "0\n").unwrap();
        assert_eq!(read_bluetooth_powered(rf.path()), Some(true));
        assert!(!read_airplane_mode(rf.path(), NetworkStatus::Offline));

        fs::write(bt.join("soft"), "1\n").unwrap();
        assert!(read_airplane_mode(rf.path(), NetworkStatus::Offline));
        assert!(!read_airplane_mode(rf.path(), NetworkStatus::Wifi));
    }
}
