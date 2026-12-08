use crate::{shortcuts, storage};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};

const FILE_NAME: &str = "com.chipichapa.raesir.desktop";
#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const RUN_VALUE: &str = "Raesir";

pub fn desktop_entry_text(exe: &Path, in_flatpak: bool) -> String {
    let exec = if in_flatpak {
        format!("flatpak run {} --autostart", storage::APP_ID)
    } else {
        format!(
            "{} --autostart",
            shortcuts::quote_desktop_exec_arg(&exe.to_string_lossy())
        )
    };
    format!(
        "[Desktop Entry]\nType=Application\nName=Raesir\nComment=One library for your games\nExec={exec}\nIcon={}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        storage::APP_ID
    )
}

pub fn windows_run_command(exe: &Path) -> String {
    format!("\"{}\" --autostart", exe.display())
}

pub fn apply_desktop_entry(
    dir: &Path,
    exe: &Path,
    in_flatpak: bool,
    enabled: bool,
) -> Result<(), String> {
    for old_id in storage::PREVIOUS_APP_IDS {
        let old = dir.join(format!("{old_id}.desktop"));
        if let Err(err) = fs::remove_file(&old)
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err(format!("Could not remove {}: {err}", old.display()));
        }
    }
    let path = dir.join(FILE_NAME);
    if !enabled {
        return match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(format!("Could not remove {}: {err}", path.display())),
        };
    }
    let text = desktop_entry_text(exe, in_flatpak);
    if fs::read_to_string(&path).is_ok_and(|existing| existing == text) {
        return Ok(());
    }
    fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let mut temp = tempfile::NamedTempFile::new_in(dir)
        .map_err(|e| format!("Could not stage {}: {e}", path.display()))?;
    temp.write_all(text.as_bytes())
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    temp.persist(&path)
        .map_err(|e| format!("Could not save {}: {e}", path.display()))?;
    Ok(())
}

#[cfg(windows)]
pub(crate) fn read_hkcu_string(subkey: &str, name: &str) -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};

    let wide = |s: &str| -> Vec<u16> { OsStr::new(s).encode_wide().chain([0]).collect() };
    let key = wide(subkey);
    let val_name = wide(name);
    let mut buf = vec![0u16; 1024];
    loop {
        let mut bytes = (buf.len() * 2) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                val_name.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        match status {
            0 => {
                let len = (bytes as usize / 2).min(buf.len());
                let end = buf[..len].iter().position(|&c| c == 0).unwrap_or(len);
                return Some(String::from_utf16_lossy(&buf[..end]));
            }
            234 if (bytes as usize) / 2 > buf.len() => buf.resize(bytes as usize / 2 + 1, 0),
            _ => return None,
        }
    }
}

#[cfg(windows)]
pub(crate) fn write_hkcu_string(subkey: &str, name: &str, value: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};

    let wide = |s: &str| -> Vec<u16> { OsStr::new(s).encode_wide().chain([0]).collect() };
    let key = wide(subkey);
    let val_name = wide(name);
    let data = wide(value);
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            val_name.as_ptr(),
            REG_SZ,
            data.as_ptr().cast(),
            (data.len() * 2) as u32,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(format!("Could not update HKCU\\{subkey}: error {status}"))
    }
}

#[cfg(windows)]
fn delete_hkcu_value(subkey: &str, name: &str) -> Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyValueW};

    let wide = |s: &str| -> Vec<u16> { OsStr::new(s).encode_wide().chain([0]).collect() };
    let key = wide(subkey);
    let val_name = wide(name);
    let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), val_name.as_ptr()) };
    if status == 0 || status == 2 {
        Ok(())
    } else {
        Err(format!("Could not remove HKCU\\{subkey}\\{name}: error {status}"))
    }
}

#[cfg(windows)]
pub fn apply_windows_run_key(subkey: &str, exe: &Path, enabled: bool) -> Result<(), String> {
    if !enabled {
        return delete_hkcu_value(subkey, RUN_VALUE);
    }
    let command = windows_run_command(exe);
    if read_hkcu_string(subkey, RUN_VALUE).as_deref() == Some(command.as_str()) {
        return Ok(());
    }
    write_hkcu_string(subkey, RUN_VALUE, &command)
}

#[derive(Debug, PartialEq, Eq)]
enum Target {
    DesktopDir(PathBuf),
    #[cfg(windows)]
    WindowsRunKey(String),
}

fn resolve_target(is_default_data_dir: bool) -> Option<Target> {
    if let Some(dir) = env::var_os("RAESIR_AUTOSTART_DIR").filter(|v| !v.is_empty()) {
        return Some(Target::DesktopDir(PathBuf::from(dir)));
    }
    #[cfg(windows)]
    if let Some(key) = env::var_os("RAESIR_AUTOSTART_KEY").filter(|v| !v.is_empty()) {
        return Some(Target::WindowsRunKey(key.to_string_lossy().into_owned()));
    }
    if !is_default_data_dir || env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return None;
    }
    #[cfg(windows)]
    {
        Some(Target::WindowsRunKey(RUN_KEY.to_owned()))
    }
    #[cfg(target_os = "linux")]
    {
        let home = crate::platform::home()?;
        Some(Target::DesktopDir(
            crate::ferestre::host_dir(&home, "XDG_CONFIG_HOME", ".config").join("autostart"),
        ))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        None
    }
}

pub fn sync(enabled: bool, is_default_data_dir: bool) -> Result<(), String> {
    let Some(target) = resolve_target(is_default_data_dir) else {
        return Ok(());
    };
    let exe = shortcuts::own_exe()?;
    match target {
        Target::DesktopDir(dir) => apply_desktop_entry(&dir, &exe, shortcuts::in_flatpak(), enabled),
        #[cfg(windows)]
        Target::WindowsRunKey(key) => apply_windows_run_key(&key, &exe, enabled),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_writes_updates_and_removes_xdg_autostart_entry() {
        let dir = tempfile::tempdir().unwrap();
        let autostart = dir.path().join("autostart");
        let exe = Path::new("/opt/My Apps/raesir");

        apply_desktop_entry(&autostart, exe, false, true).unwrap();
        let file = autostart.join(FILE_NAME);
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("Exec=\"/opt/My Apps/raesir\" --autostart\n"), "{text}");
        assert!(text.contains("Icon=com.chipichapa.raesir\n"), "{text}");
        assert!(text.contains("X-GNOME-Autostart-enabled=true\n"), "{text}");

        apply_desktop_entry(&autostart, Path::new("/app/bin/raesir"), true, true).unwrap();
        let flatpak_text = fs::read_to_string(&file).unwrap();
        assert!(
            flatpak_text.contains("Exec=flatpak run com.chipichapa.raesir --autostart\n"),
            "{flatpak_text}"
        );

        apply_desktop_entry(&autostart, exe, false, false).unwrap();
        assert!(!file.exists());
        apply_desktop_entry(&autostart, exe, false, false).unwrap();
    }

    #[test]
    fn toggle_cleans_up_legacy_autostart_files() {
        let dir = tempfile::tempdir().unwrap();
        let legacy = dir.path().join(format!("{}.desktop", storage::PREVIOUS_APP_IDS[0]));
        fs::write(&legacy, "[Desktop Entry]\n").unwrap();
        apply_desktop_entry(dir.path(), Path::new("/usr/bin/raesir"), false, false).unwrap();
        assert!(!legacy.exists());
        assert!(!dir.path().join(FILE_NAME).exists());
    }

    #[test]
    fn windows_run_command_quotes_executable_path() {
        assert_eq!(
            windows_run_command(Path::new(r"C:\Program Files\Raesir\raesir.exe")),
            r#""C:\Program Files\Raesir\raesir.exe" --autostart"#
        );
    }

    #[test]
    fn non_default_data_dir_leaves_system_autostart_untouched() {
        if env::var_os("RAESIR_AUTOSTART_DIR").is_none() {
            assert_eq!(resolve_target(false), None);
        }
    }
}
