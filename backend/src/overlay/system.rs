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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub secured: bool,
    pub active: bool,
    pub known: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothDevice {
    pub mac: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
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
        if host_has("brightnessctl") {
            let out = host_command("brightnessctl")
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
        if host_has("rfkill") {
            let out = host_command("rfkill")
                .args([if enable { "block" } else { "unblock" }, "all"])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("rfkill failed: {e}"))?;
            any_ok |= out.status.success();
        }
        if host_has("nmcli") {
            let out = host_command("nmcli")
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
        if host_has("nmcli") {
            let out = host_command("nmcli")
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
        if host_has("nmcli") {
            let out = host_command("nmcli")
                .args(["radio", "wifi", if enable { "on" } else { "off" }])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("nmcli failed: {e}"))?;
            if out.status.success() {
                return Ok(());
            }
        }
        if host_has("rfkill") {
            let out = host_command("rfkill")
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
        if host_has("bluetoothctl") {
            let out = host_command("bluetoothctl")
                .args(["power", if enable { "on" } else { "off" }])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("bluetoothctl failed: {e}"))?;
            if out.status.success() {
                return Ok(());
            }
        }
        if host_has("rfkill") {
            let out = host_command("rfkill")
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

pub fn list_wifi_networks(rescan: bool) -> Result<Vec<WifiNetwork>, String> {
    #[cfg(target_os = "linux")]
    {
        if !host_has("nmcli") {
            return Err("nmcli is not available".into());
        }
        let known_out = host_command("nmcli")
            .args(["-t", "-f", "NAME,TYPE", "connection", "show"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("nmcli failed: {e}"))?;
        let known = parse_nmcli_known_wifi(&String::from_utf8_lossy(&known_out.stdout));

        let rescan_arg = if rescan { "yes" } else { "no" };
        let out = host_command("nmcli")
            .args([
                "-t",
                "-f",
                "ACTIVE,SSID,SIGNAL,SECURITY",
                "device",
                "wifi",
                "list",
                "--rescan",
                rescan_arg,
            ])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("nmcli wifi list failed: {e}"))?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            return Err(if stderr.is_empty() {
                "Could not list Wi-Fi networks".into()
            } else {
                stderr
            });
        }
        Ok(parse_nmcli_wifi_list(
            &String::from_utf8_lossy(&out.stdout),
            &known,
        ))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = rescan;
        Err("Wi-Fi management is available on Linux".into())
    }
}

pub fn connect_wifi(ssid: &str, password: Option<&str>) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if !host_has("nmcli") {
            return Err("nmcli is not available".into());
        }
        if password.is_none() {
            let up = host_command("nmcli")
                .args(["connection", "up", "id", ssid])
                .stdin(Stdio::null())
                .output();
            if let Ok(out) = up
                && out.status.success()
            {
                return Ok(());
            }
        }
        let mut cmd = host_command("nmcli");
        cmd.args(["device", "wifi", "connect", ssid]);
        if let Some(pw) = password {
            cmd.args(["password", pw]);
        }
        let out = cmd
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("nmcli connect failed: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_owned();
            let msg = if !stderr.is_empty() { stderr } else { stdout };
            Err(if msg.is_empty() {
                format!("Could not connect to {ssid}")
            } else {
                msg
            })
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (ssid, password);
        Err("Wi-Fi management is available on Linux".into())
    }
}

pub fn disconnect_wifi(ssid: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let out = host_command("nmcli")
            .args(["connection", "down", "id", ssid])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("nmcli failed: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            Err(if stderr.is_empty() {
                format!("Could not disconnect {ssid}")
            } else {
                stderr
            })
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = ssid;
        Err("Wi-Fi management is available on Linux".into())
    }
}

pub fn forget_wifi(ssid: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let out = host_command("nmcli")
            .args(["connection", "delete", "id", ssid])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("nmcli failed: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            Err(if stderr.is_empty() {
                format!("Could not forget {ssid}")
            } else {
                stderr
            })
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = ssid;
        Err("Wi-Fi management is available on Linux".into())
    }
}

pub fn list_bluetooth_devices(scan_secs: u64) -> Result<Vec<BluetoothDevice>, String> {
    #[cfg(target_os = "linux")]
    {
        if !host_has("bluetoothctl") {
            return Err("bluetoothctl is not available".into());
        }
        if scan_secs > 0 {
            let timeout = scan_secs.clamp(1, 10).to_string();
            let _ = host_command("bluetoothctl")
                .args(["--timeout", &timeout, "scan", "on"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let all_out = host_command("bluetoothctl")
            .arg("devices")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("bluetoothctl failed: {e}"))?;
        let paired_out = host_command("bluetoothctl")
            .args(["devices", "Paired"])
            .stdin(Stdio::null())
            .output()
            .ok();
        let connected_out = host_command("bluetoothctl")
            .args(["devices", "Connected"])
            .stdin(Stdio::null())
            .output()
            .ok();
        Ok(parse_bluetoothctl_devices(
            &String::from_utf8_lossy(&all_out.stdout),
            paired_out
                .as_ref()
                .map(|o| String::from_utf8_lossy(&o.stdout))
                .as_deref()
                .unwrap_or(""),
            connected_out
                .as_ref()
                .map(|o| String::from_utf8_lossy(&o.stdout))
                .as_deref()
                .unwrap_or(""),
        ))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = scan_secs;
        Err("Bluetooth management is available on Linux".into())
    }
}

pub fn connect_bluetooth(mac: &str, paired: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if !host_has("bluetoothctl") {
            return Err("bluetoothctl is not available".into());
        }
        if !paired {
            let pair = host_command("bluetoothctl")
                .args(["pair", mac])
                .stdin(Stdio::null())
                .output()
                .map_err(|e| format!("bluetoothctl pair failed: {e}"))?;
            let combined = format!(
                "{}{}",
                String::from_utf8_lossy(&pair.stdout),
                String::from_utf8_lossy(&pair.stderr)
            );
            if !pair.status.success() && !combined.to_ascii_lowercase().contains("alreadyexists") {
                let msg = combined.trim().to_owned();
                return Err(if msg.is_empty() {
                    format!("Could not pair {mac}")
                } else {
                    msg
                });
            }
            let _ = host_command("bluetoothctl")
                .args(["trust", mac])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
        let out = host_command("bluetoothctl")
            .args(["connect", mac])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("bluetoothctl connect failed: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            let msg = format!(
                "{} {}",
                String::from_utf8_lossy(&out.stdout).trim(),
                String::from_utf8_lossy(&out.stderr).trim()
            )
            .trim()
            .to_owned();
            Err(if msg.is_empty() {
                format!("Could not connect {mac}")
            } else {
                msg
            })
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (mac, paired);
        Err("Bluetooth management is available on Linux".into())
    }
}

pub fn disconnect_bluetooth(mac: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let out = host_command("bluetoothctl")
            .args(["disconnect", mac])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("bluetoothctl failed: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!("Could not disconnect {mac}"))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = mac;
        Err("Bluetooth management is available on Linux".into())
    }
}

pub fn remove_bluetooth(mac: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let out = host_command("bluetoothctl")
            .args(["remove", mac])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("bluetoothctl failed: {e}"))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!("Could not remove {mac}"))
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = mac;
        Err("Bluetooth management is available on Linux".into())
    }
}

#[cfg(any(target_os = "linux", test))]
fn split_nmcli_terse(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                current.push(next);
            }
        } else if ch == ':' {
            fields.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    fields.push(current);
    fields
}

#[cfg(any(target_os = "linux", test))]
fn parse_nmcli_known_wifi(stdout: &str) -> std::collections::HashSet<String> {
    let mut known = std::collections::HashSet::new();
    for line in stdout.lines() {
        let parts = split_nmcli_terse(line);
        if parts.len() >= 2 && parts[1].contains("wireless") && !parts[0].is_empty() {
            known.insert(parts[0].clone());
        }
    }
    known
}

#[cfg(any(target_os = "linux", test))]
fn parse_nmcli_wifi_list(
    stdout: &str,
    known: &std::collections::HashSet<String>,
) -> Vec<WifiNetwork> {
    let mut by_ssid: std::collections::HashMap<String, WifiNetwork> =
        std::collections::HashMap::new();
    for line in stdout.lines() {
        let parts = split_nmcli_terse(line);
        if parts.len() < 4 {
            continue;
        }
        let active = parts[0].trim().eq_ignore_ascii_case("yes") || parts[0].trim() == "*";
        let ssid = parts[1].trim().to_owned();
        if ssid.is_empty() {
            continue;
        }
        let signal = parts[2].trim().parse::<u8>().unwrap_or(0).min(100);
        let security = parts[3].trim();
        let secured = !security.is_empty() && security != "--";
        let is_known = active || known.contains(&ssid);
        by_ssid
            .entry(ssid.clone())
            .and_modify(|existing| {
                existing.active |= active;
                existing.known |= is_known;
                existing.secured |= secured;
                existing.signal = existing.signal.max(signal);
            })
            .or_insert(WifiNetwork {
                ssid,
                signal,
                secured,
                active,
                known: is_known,
            });
    }
    let mut out: Vec<WifiNetwork> = by_ssid.into_values().collect();
    out.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then_with(|| b.known.cmp(&a.known))
            .then_with(|| b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase()))
    });
    out
}

#[cfg(any(target_os = "linux", test))]
fn parse_bluetoothctl_line(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix("Device ")?;
    let (mac, name) = rest.split_once(' ')?;
    let mac = mac.trim();
    if mac.len() != 17 || mac.bytes().filter(|&b| b == b':').count() != 5 {
        return None;
    }
    Some((mac.to_ascii_uppercase(), name.trim().to_owned()))
}

#[cfg(any(target_os = "linux", test))]
fn is_bare_mac_name(name: &str, mac: &str) -> bool {
    name.is_empty() || name.replace('-', ":").eq_ignore_ascii_case(mac)
}

#[cfg(any(target_os = "linux", test))]
fn parse_bluetoothctl_devices(
    all_stdout: &str,
    paired_stdout: &str,
    connected_stdout: &str,
) -> Vec<BluetoothDevice> {
    let paired: std::collections::HashSet<String> = paired_stdout
        .lines()
        .filter_map(parse_bluetoothctl_line)
        .map(|(m, _)| m)
        .collect();
    let connected: std::collections::HashSet<String> = connected_stdout
        .lines()
        .filter_map(parse_bluetoothctl_line)
        .map(|(m, _)| m)
        .collect();
    let mut by_mac: std::collections::HashMap<String, BluetoothDevice> =
        std::collections::HashMap::new();
    for line in all_stdout
        .lines()
        .chain(paired_stdout.lines())
        .chain(connected_stdout.lines())
    {
        let Some((mac, name)) = parse_bluetoothctl_line(line) else {
            continue;
        };
        let is_paired = paired.contains(&mac);
        let is_connected = connected.contains(&mac);
        if !is_paired && !is_connected && is_bare_mac_name(&name, &mac) {
            continue;
        }
        by_mac
            .entry(mac.clone())
            .and_modify(|d| {
                d.paired |= is_paired;
                d.connected |= is_connected;
                if is_bare_mac_name(&d.name, &mac) && !is_bare_mac_name(&name, &mac) {
                    d.name = name.clone();
                }
            })
            .or_insert(BluetoothDevice {
                mac,
                name,
                paired: is_paired,
                connected: is_connected,
            });
    }
    let mut out: Vec<BluetoothDevice> = by_mac.into_values().collect();
    out.sort_by(|a, b| {
        b.connected
            .cmp(&a.connected)
            .then_with(|| b.paired.cmp(&a.paired))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

pub fn in_gamescope_session() -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    std::env::var_os("GAMESCOPE_WAYLAND_DISPLAY").is_some()
        || std::env::var("SteamGamepadUI").as_deref() == Ok("1")
        || std::env::var("XDG_CURRENT_DESKTOP")
            .is_ok_and(|d| d.to_ascii_lowercase().contains("gamescope"))
}

pub fn run_power_action(action: PowerAction) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if action == PowerAction::DesktopMode {
            if !in_gamescope_session() {
                return Err("Already in Desktop Mode".into());
            }
            if host_has("steamos-session-select") {
                host_command("steamos-session-select")
                    .arg("plasma")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| format!("steamos-session-select failed: {e}"))?;
                return Ok(());
            }
            let sid = std::env::var("XDG_SESSION_ID")
                .map_err(|_| "No active graphical session to switch from")?;
            host_command("loginctl")
                .args(["terminate-session", &sid])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("loginctl failed: {e}"))?;
            return Ok(());
        }
        let (program, args): (&str, &[&str]) = match action {
            PowerAction::Sleep => ("systemctl", &["suspend"]),
            PowerAction::DesktopMode => unreachable!(),
            PowerAction::Reboot => ("systemctl", &["reboot"]),
            PowerAction::Shutdown => ("systemctl", &["poweroff"]),
        };
        let out = host_command(program)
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
fn in_flatpak() -> bool {
    Path::new("/.flatpak-info").is_file()
}

#[cfg(target_os = "linux")]
fn host_command(program: &str) -> Command {
    if in_flatpak() {
        let mut cmd = Command::new("flatpak-spawn");
        cmd.args(["--host", program]);
        cmd
    } else {
        Command::new(program)
    }
}

#[cfg(target_os = "linux")]
fn host_has(program: &str) -> bool {
    if in_flatpak() {
        Command::new("flatpak-spawn")
            .args(["--host", "sh", "-c", "command -v \"$1\" >/dev/null 2>&1", "_", program])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    } else {
        in_path(program).is_some()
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

    #[test]
    fn parses_nmcli_wifi_list_and_bluetoothctl_devices() {
        let known = parse_nmcli_known_wifi("Home\\:5G:802-11-wireless\neth0:802-3-ethernet\n");
        assert!(known.contains("Home:5G"));
        assert!(!known.contains("eth0"));

        let wifi = parse_nmcli_wifi_list(
            "no:CafeWiFi:42:--\nno:Home\\:5G:65:WPA2\nyes:Home\\:5G:88:WPA2\nno::99:WPA2\nno:Neighbor:90:WPA2\n",
            &known,
        );
        assert_eq!(wifi.len(), 3);
        assert_eq!(wifi[0].ssid, "Home:5G");
        assert!(wifi[0].active && wifi[0].known && wifi[0].secured && wifi[0].signal == 88);
        assert_eq!(wifi[1].ssid, "Neighbor");
        assert!(!wifi[1].active && !wifi[1].known && wifi[1].secured);
        assert_eq!(wifi[2].ssid, "CafeWiFi");
        assert!(!wifi[2].secured);

        let bt = parse_bluetoothctl_devices(
            "Device AA:BB:CC:DD:EE:01 AA-BB-CC-DD-EE-01\nDevice AA:BB:CC:DD:EE:02 AirPods Pro\nDevice AA:BB:CC:DD:EE:03 Xbox Controller\n",
            "Device AA:BB:CC:DD:EE:02 AirPods Pro\nDevice AA:BB:CC:DD:EE:03 Xbox Controller\n",
            "Device AA:BB:CC:DD:EE:03 Xbox Controller\n",
        );
        assert_eq!(bt.len(), 2);
        assert_eq!(bt[0].name, "Xbox Controller");
        assert!(bt[0].connected && bt[0].paired);
        assert_eq!(bt[1].name, "AirPods Pro");
        assert!(!bt[1].connected && bt[1].paired);
    }
}
