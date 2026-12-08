use crate::{discovery, util};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

const TOOL_DIR: &str = "heroic_gogdl";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoreTool {
    pub name: &'static str,
    pub env: &'static str,
    pub repo: &'static str,
    pub version: &'static str,
    pub on_path: bool,
    pub assets: &'static [(&'static str, &'static str, &'static str, &'static str)],
}

pub const GOGDL: StoreTool = StoreTool {
    name: "gogdl",
    env: "RAESIR_GOGDL_BIN",
    repo: "Heroic-Games-Launcher/heroic-gogdl",
    version: "v1.3.0",
    on_path: true,
    assets: &[
        (
            "linux",
            "x86_64",
            "gogdl_linux_x86_64",
            "cba013d42767c808237c437335ab1d56f58405d07e8f37b3324d264ea5c49655",
        ),
        (
            "linux",
            "aarch64",
            "gogdl_linux_arm64",
            "c49e1519146523ec94f33e2d21eedcc9a167004d7da218621e6d5fb84a7a0f4c",
        ),
        (
            "windows",
            "x86_64",
            "gogdl_windows_x86_64.exe",
            "69ea54467371803f681d6c39805992e3a4b8ddccb44ac8a1de7b1e3c80deaeec",
        ),
        (
            "windows",
            "aarch64",
            "gogdl_windows_arm64.exe",
            "a3dbb818530d21caad40f56136d3520966c151c7b205dd835bdbd53b63467e73",
        ),
    ],
};

pub const COMET: StoreTool = StoreTool {
    name: "comet",
    env: "RAESIR_COMET_BIN",
    repo: "imLinguin/comet",
    version: "v0.4.1",
    on_path: false,
    assets: &[
        (
            "linux",
            "x86_64",
            "comet-x86_64-unknown-linux-gnu",
            "868dd0b510f2c1c63a524b8e0466dd92bb2aecdb697217a690bf9effd04d3a5a",
        ),
        (
            "linux",
            "aarch64",
            "comet-aarch64-unknown-linux-gnu",
            "33c52a7f4747e4e3340b1de955683679e33d01ba1a4fd2f9d79d7eb4dc229fc8",
        ),
        (
            "windows",
            "x86_64",
            "comet-x86_64-pc-windows-msvc.exe",
            "35c8b1a7d82b9a03839bca9238ed1e68d1c2718ebeb1a0530b26c5f89885b876",
        ),
        (
            "windows",
            "aarch64",
            "comet-aarch64-pc-windows-msvc.exe",
            "ef57dda0f5f1513a0b9f068818f58f8c29528b46d5290ad01f6260af30e04127",
        ),
    ],
};

impl StoreTool {
    pub fn data_bin(&self, data_dir: &Path) -> PathBuf {
        data_dir
            .join("tools/bin")
            .join(format!("{}{}", self.name, std::env::consts::EXE_SUFFIX))
    }

    pub fn asset_for(&self, os: &str, arch: &str) -> Option<(&'static str, &'static str)> {
        self.assets
            .iter()
            .find(|(o, a, _, _)| *o == os && *a == arch)
            .map(|(_, _, file, sha)| (*file, *sha))
    }

    pub fn current_asset(&self) -> Option<(&'static str, &'static str)> {
        self.asset_for(std::env::consts::OS, std::env::consts::ARCH)
    }

    pub fn download_url(&self, asset: &str) -> String {
        format!(
            "https://github.com/{}/releases/download/{}/{asset}",
            self.repo, self.version
        )
    }

    pub fn supported(&self) -> bool {
        self.current_asset().is_some()
    }

    pub fn find(&self, data_dir: &Path, custom: Option<&Path>) -> Option<PathBuf> {
        if let Some(env_bin) = std::env::var_os(self.env).map(PathBuf::from)
            && env_bin.is_file()
        {
            return Some(env_bin);
        }
        if let Some(custom) = custom {
            if custom.is_file() {
                return Some(custom.to_path_buf());
            }
            let nested = custom.join(format!("{}{}", self.name, std::env::consts::EXE_SUFFIX));
            if nested.is_file() {
                return Some(nested);
            }
        }
        let managed = self.data_bin(data_dir);
        if managed.is_file() {
            return Some(managed);
        }
        if self.on_path
            && let Some(found) = discovery::program(self.name)
        {
            return Some(PathBuf::from(found));
        }
        None
    }

    pub fn managed_installed(&self, data_dir: &Path) -> bool {
        self.data_bin(data_dir).is_file()
    }

    pub fn ensure(&self, data_dir: &Path, custom: Option<&Path>) -> Result<PathBuf, String> {
        static LOCK: Mutex<()> = Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let managed = self.data_bin(data_dir);
        if let Some(found) = self.find(data_dir, custom) {
            if found != managed {
                return Ok(found);
            }
            if let Some((_, pin)) = self.current_asset()
                && sha256_file(&managed).is_ok_and(|sum| sum == pin)
            {
                return Ok(managed);
            }
        }
        if crate::http::network_disabled() {
            return Err(format!("{} is not installed and network access is disabled", self.name));
        }
        let (asset, pin) = self.current_asset().ok_or_else(|| {
            format!(
                "{} has no build for {} {}",
                self.name,
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;
        download_pinned_binary(&self.download_url(asset), pin, &managed)?;
        Ok(managed)
    }

    pub fn uninstall_managed(&self, data_dir: &Path) -> Result<(), String> {
        let managed = self.data_bin(data_dir);
        match fs::remove_file(&managed) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("Could not remove {}: {e}", managed.display())),
        }
    }
}

pub fn sha256_bytes(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

pub fn download_pinned_bytes(url: &str, expected_sha256: &str, max_bytes: u64) -> Result<Vec<u8>, String> {
    let client = crate::http::build(
        reqwest::blocking::Client::builder(),
        Duration::from_secs(90),
    )?;
    let response = client
        .get(url)
        .send()
        .map_err(|e| format!("Failed to download {url}: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Download failed for {url}: {e}"))?;
    let bytes = util::read_limited(response, max_bytes)
        .map_err(|e| format!("Could not read download from {url}: {e}"))?
        .ok_or_else(|| format!("Download from {url} exceeded the size limit"))?;
    let actual = sha256_bytes(&bytes);
    if actual != expected_sha256 {
        return Err(format!(
            "Downloaded file did not match expected SHA-256 (got {actual})"
        ));
    }
    Ok(bytes)
}

pub fn write_atomic_bytes(dest: &Path, bytes: &[u8], executable: bool) -> Result<(), String> {
    let parent = dest
        .parent()
        .ok_or_else(|| format!("{} has no parent directory", dest.display()))?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    tmp.write_all(bytes)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    let _ = executable;
    tmp.persist(dest)
        .map(|_| ())
        .map_err(|e| format!("Could not save {}: {}", dest.display(), e.error))
}

fn download_pinned_binary(url: &str, expected_sha256: &str, dest: &Path) -> Result<(), String> {
    let bytes = download_pinned_bytes(url, expected_sha256, 128 * 1024 * 1024)?;
    write_atomic_bytes(dest, &bytes, true)
}

#[derive(Clone, Debug)]
pub struct GogdlOutput {
    pub stdout: String,
    pub stderr: String,
    pub success: bool,
    pub code: Option<i32>,
}

impl GogdlOutput {
    pub fn error_summary(&self) -> String {
        self.stderr
            .lines()
            .chain(self.stdout.lines())
            .map(str::trim)
            .rfind(|line| !line.is_empty())
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Gogdl {
    pub bin: PathBuf,
    pub auth_file: PathBuf,
    pub config_dir: PathBuf,
}

impl Gogdl {
    pub fn new(bin: PathBuf, data_dir: &Path) -> Self {
        Self {
            bin,
            auth_file: super::auth_file(data_dir),
            config_dir: super::gogdl_config_dir(data_dir),
        }
    }

    pub fn locate(data_dir: &Path, custom: Option<&Path>) -> Result<Self, String> {
        let bin = GOGDL
            .find(data_dir, custom)
            .ok_or_else(|| "gogdl was not found. Install GOG support in Settings → Providers.".to_owned())?;
        Ok(Self::new(bin, data_dir))
    }

    pub fn locate_or_install(data_dir: &Path, custom: Option<&Path>) -> Result<Self, String> {
        let bin = GOGDL.ensure(data_dir, custom)?;
        Ok(Self::new(bin, data_dir))
    }

    pub fn manifest_file(&self, app_name: &str) -> PathBuf {
        manifest_file(&self.config_dir, app_name)
    }

    pub fn support_dir(&self, app_name: &str) -> PathBuf {
        support_dir(&self.config_dir, app_name)
    }

    pub fn run<S: AsRef<str>>(&self, args: &[S]) -> Result<GogdlOutput, String> {
        self.run_within(args, Duration::from_secs(60))
    }

    pub fn run_within<S: AsRef<str>>(
        &self,
        args: &[S],
        timeout: Duration,
    ) -> Result<GogdlOutput, String> {
        if let Some(parent) = self.auth_file.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::create_dir_all(&self.config_dir).map_err(|e| e.to_string())?;
        let mut command = Command::new(&self.bin);
        command
            .arg("--auth-config-path")
            .arg(&self.auth_file)
            .args(args.iter().map(AsRef::as_ref))
            .env("GOGDL_CONFIG_PATH", &self.config_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(dir) = self.bin.parent().filter(|d| d.is_dir()) {
            command.current_dir(dir);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command
            .spawn()
            .map_err(|e| format!("Could not start {}: {e}", self.bin.display()))?;
        let mut stdout_pipe = child.stdout.take();
        let mut stderr_pipe = child.stderr.take();
        let out_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(pipe) = stdout_pipe.take() {
                let _ = pipe.take(8 * 1024 * 1024).read_to_end(&mut buf);
            }
            String::from_utf8_lossy(&buf).into_owned()
        });
        let err_thread = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(pipe) = stderr_pipe.take() {
                let _ = pipe.take(2 * 1024 * 1024).read_to_end(&mut buf);
            }
            String::from_utf8_lossy(&buf).into_owned()
        });
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if start.elapsed() >= timeout {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "gogdl did not answer within {} s",
                    timeout.as_secs()
                ));
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let stdout = out_thread.join().unwrap_or_default();
        let stderr = err_thread.join().unwrap_or_default();
        Ok(GogdlOutput {
            stdout,
            stderr,
            success: status.success(),
            code: status.code(),
        })
    }
}

pub fn manifest_file(config_dir: &Path, app_name: &str) -> PathBuf {
    config_dir.join(TOOL_DIR).join("manifests").join(app_name)
}

pub fn support_dir(config_dir: &Path, app_name: &str) -> PathBuf {
    config_dir.join(TOOL_DIR).join("gog-support").join(app_name)
}

pub fn redact_args(args: &[String]) -> Vec<String> {
    let mut out = args.to_vec();
    for (i, arg) in args.iter().enumerate() {
        if matches!(
            arg.as_str(),
            "--code" | "--access-token" | "--refresh-token"
        ) && i + 1 < out.len()
        {
            out[i + 1] = "<redacted>".into();
        }
    }
    out
}

pub fn last_json_object(text: &str) -> Option<serde_json::Value> {
    text.lines()
        .rev()
        .map(str::trim)
        .filter(|line| line.starts_with('{'))
        .find_map(|line| serde_json::from_str(line).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_pins_and_urls_are_valid_sha256() {
        for tool in [GOGDL, COMET] {
            for (os, arch, file, sha) in tool.assets {
                assert_eq!(sha.len(), 64, "{} {os} {arch} {file}", tool.name);
                assert!(
                    sha.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                    "{} {sha}",
                    tool.name
                );
            }
            assert!(tool.current_asset().is_some());
        }
        assert_eq!(
            GOGDL.download_url("gogdl_linux_x86_64"),
            "https://github.com/Heroic-Games-Launcher/heroic-gogdl/releases/download/v1.3.0/gogdl_linux_x86_64"
        );
        assert_eq!(
            COMET.download_url("comet-x86_64-unknown-linux-gnu"),
            "https://github.com/imLinguin/comet/releases/download/v0.4.1/comet-x86_64-unknown-linux-gnu"
        );
    }

    #[test]
    fn redacts_secrets_and_parses_last_json_object() {
        let args = [
            "auth",
            "--code",
            "secret-code",
            "--access-token",
            "tok",
            "--refresh-token",
            "ref",
        ]
        .map(String::from);
        assert_eq!(
            redact_args(&args),
            [
                "auth",
                "--code",
                "<redacted>",
                "--access-token",
                "<redacted>",
                "--refresh-token",
                "<redacted>"
            ]
        );
        let doc = last_json_object("noise\n{\"ok\":true}\nmore\n").unwrap();
        assert_eq!(doc["ok"], true);
        assert!(last_json_object("null\n").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn gogdl_runner_passes_auth_and_config_and_enforces_timeout() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fake-gogdl");
        fs::write(
            &fake,
            "#!/bin/sh\necho \"$GOGDL_CONFIG_PATH\"\necho \"$@\"\necho '{\"ok\":1}'\n",
        )
        .unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();

        let data = dir.path().join("data");
        let gogdl = Gogdl::new(fake, &data);
        let out = gogdl.run(&["info", "42"]).unwrap();
        assert!(out.success);
        assert!(out.stdout.contains(&data.join("gog_store/gogdl").to_string_lossy().to_string()));
        assert!(out.stdout.contains("--auth-config-path"));
        assert!(out.stdout.contains("info 42"));
        assert_eq!(last_json_object(&out.stdout).unwrap()["ok"], 1);

        let sleeper = dir.path().join("slow-gogdl");
        fs::write(&sleeper, "#!/bin/sh\nsleep 5\n").unwrap();
        fs::set_permissions(&sleeper, fs::Permissions::from_mode(0o755)).unwrap();
        let slow = Gogdl::new(sleeper, &data);
        let err = slow.run_within(&["auth"], Duration::from_millis(200)).unwrap_err();
        assert!(err.contains("did not answer"), "{err}");
    }
}
