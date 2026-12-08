use crate::{discovery, http};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

pub const VERSION: &str = "v1.69.1";
pub const REMOTE_NAME: &str = "raesir";
pub const ENV_BIN: &str = "RAESIR_RCLONE_BIN";
const EXIT_DIR_NOT_FOUND: i32 = 3;

const NET_FLAGS: [&str; 14] = [
    "--contimeout",
    "20s",
    "--timeout",
    "60s",
    "--retries",
    "3",
    "--retries-sleep",
    "15s",
    "--low-level-retries",
    "8",
    "--tpslimit",
    "4",
    "--tpslimit-burst",
    "4",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Folder,
    Drive,
    Dropbox,
    OneDrive,
    Box,
    Smb,
    WebDav,
    Ftp,
    Custom,
}

impl Provider {
    pub const ALL: [Provider; 9] = [
        Provider::Folder,
        Provider::Drive,
        Provider::Dropbox,
        Provider::OneDrive,
        Provider::Box,
        Provider::Smb,
        Provider::WebDav,
        Provider::Ftp,
        Provider::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "Local / shared folder",
            Self::Drive => "Google Drive",
            Self::Dropbox => "Dropbox",
            Self::OneDrive => "OneDrive",
            Self::Box => "Box",
            Self::Smb => "SMB share",
            Self::WebDav => "WebDAV",
            Self::Ftp => "FTP",
            Self::Custom => "Custom rclone remote",
        }
    }

    pub fn uses_rclone(self) -> bool {
        self != Self::Folder
    }

    pub fn is_server(self) -> bool {
        matches!(self, Self::Smb | Self::WebDav | Self::Ftp)
    }

    pub fn is_oauth(self) -> bool {
        matches!(
            self,
            Self::Drive | Self::Dropbox | Self::OneDrive | Self::Box
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConfig {
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub vendor: String,
}

pub fn managed_binary_path(data_dir: &Path) -> PathBuf {
    data_dir
        .join("tools")
        .join("bin")
        .join(format!("rclone{}", env::consts::EXE_SUFFIX))
}

pub fn config_path(data_dir: &Path) -> PathBuf {
    data_dir.join("rclone.conf")
}

pub fn find_binary(data_dir: &Path) -> Option<PathBuf> {
    if let Some(p) = env::var_os(ENV_BIN).filter(|v| !v.is_empty()) {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    let managed = managed_binary_path(data_dir);
    if managed.is_file() {
        return Some(managed);
    }
    discovery::program("rclone").map(PathBuf::from)
}

fn release_asset() -> Option<String> {
    let os = match env::consts::OS {
        "linux" => "linux",
        "windows" => "windows",
        "macos" => "osx",
        _ => return None,
    };
    let arch = match env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        _ => return None,
    };
    Some(format!("rclone-{VERSION}-{os}-{arch}"))
}

pub fn ensure_binary(data_dir: &Path) -> Result<PathBuf, String> {
    if let Some(found) = find_binary(data_dir) {
        return Ok(found);
    }
    if http::network_disabled() {
        return Err("rclone is not installed and network downloads are disabled.".into());
    }
    let asset = release_asset().ok_or_else(|| {
        format!(
            "rclone has no prebuilt binary for {} {}",
            env::consts::OS,
            env::consts::ARCH
        )
    })?;
    let target = managed_binary_path(data_dir);
    let bin_dir = target.parent().ok_or("Missing rclone directory")?;
    fs::create_dir_all(bin_dir).map_err(|e| e.to_string())?;
    let base = format!("https://downloads.rclone.org/{VERSION}");
    let zip_path = bin_dir.join(format!("{asset}.zip.partial"));
    let client = http::https_only()?;

    let result = (|| -> Result<(), String> {
        let sums = client
            .get(format!("{base}/SHA256SUMS"))
            .timeout(Duration::from_secs(60))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("Could not fetch rclone checksums: {e}"))?
            .text()
            .map_err(|e| e.to_string())?;
        let expected = expected_sha256(&sums, &format!("{asset}.zip"))
            .ok_or("Could not find rclone archive in SHA256SUMS")?;

        let mut resp = client
            .get(format!("{base}/{asset}.zip"))
            .timeout(Duration::from_secs(240))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("Could not download rclone: {e}"))?;
        let mut out = fs::File::create(&zip_path).map_err(|e| e.to_string())?;
        std::io::copy(&mut resp, &mut out).map_err(|e| e.to_string())?;
        out.sync_all().map_err(|e| e.to_string())?;

        if sha256_of(&zip_path)? != expected {
            return Err("Downloaded rclone archive failed SHA-256 verification.".into());
        }
        unpack_zip(&zip_path, &asset, &target)
    })();
    let _ = fs::remove_file(&zip_path);
    result?;
    Ok(target)
}

pub fn expected_sha256(sums_text: &str, filename: &str) -> Option<String> {
    sums_text.lines().find_map(|line| {
        let (hash, name) = line.trim().split_once(char::is_whitespace)?;
        (name.trim() == filename && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

fn sha256_of(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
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

fn unpack_zip(zip_path: &Path, asset: &str, target: &Path) -> Result<(), String> {
    let file = fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    let entry_name = format!("{asset}/rclone{}", env::consts::EXE_SUFFIX);
    let mut entry = archive
        .by_name(&entry_name)
        .map_err(|e| format!("Could not find {entry_name}: {e}"))?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    let parent = target.parent().ok_or("Missing rclone directory")?;
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    temp.write_all(&bytes)
        .and_then(|_| temp.as_file().sync_all())
        .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    temp.persist(target).map_err(|e| e.to_string())?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Rclone {
    pub bin: PathBuf,
    pub config: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RcloneError {
    NotFound,
    Failed(String),
}

impl std::fmt::Display for RcloneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(f, "Remote folder not found"),
            Self::Failed(msg) => write!(f, "{msg}"),
        }
    }
}

impl Rclone {
    fn build_cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(&self.bin);
        if let Some(config) = &self.config {
            cmd.arg("--config").arg(config);
        }
        cmd.arg("--ask-password=false")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        cmd
    }

    fn run(&self, args: &[&str]) -> Result<String, RcloneError> {
        let output = self
            .build_cmd(args)
            .output()
            .map_err(|e| RcloneError::Failed(format!("Could not run rclone: {e}")))?;
        match output.status.code() {
            Some(0) => Ok(String::from_utf8_lossy(&output.stdout).into_owned()),
            Some(EXIT_DIR_NOT_FOUND) => Err(RcloneError::NotFound),
            _ => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                Err(RcloneError::Failed(last_error(&stderr)))
            }
        }
    }

    pub fn connect(
        &self,
        provider: Provider,
        server: &ServerConfig,
        folder: &str,
    ) -> Result<(), RcloneError> {
        let _ = self.disconnect();
        let mut owned_args = vec![
            "config".to_owned(),
            "create".to_owned(),
            REMOTE_NAME.to_owned(),
        ];
        owned_args.extend(
            create_args(provider, server)
                .into_iter()
                .map(str::to_owned),
        );
        if provider.is_server() {
            owned_args.push("--obscure".to_owned());
        }
        let args: Vec<&str> = owned_args.iter().map(String::as_str).collect();
        self.run(&args).inspect_err(|_| {
            let _ = self.disconnect();
        })?;
        let dir = remote_path(&format!("{REMOTE_NAME}:"), folder);
        let mut mkdir = vec!["mkdir", dir.as_str()];
        mkdir.extend(NET_FLAGS);
        match self.run(&mkdir) {
            Ok(_) => Ok(()),
            Err(RcloneError::Failed(err)) if is_rate_limited(&err) => Ok(()),
            Err(err) => {
                let _ = self.disconnect();
                Err(err)
            }
        }
    }

    pub fn disconnect(&self) -> Result<(), RcloneError> {
        self.run(&["config", "delete", REMOTE_NAME]).map(drop)
    }

    pub fn list_remotes(&self) -> Result<Vec<String>, RcloneError> {
        let out = self.run(&["listremotes"])?;
        Ok(out
            .lines()
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .collect())
    }

    pub fn pull_devices(&self, remote_sync_root: &str, mirror_dir: &Path) -> Result<(), RcloneError> {
        let dest = mirror_dir.join(super::format::DEVICES_DIR);
        let src = remote_path(remote_sync_root, super::format::DEVICES_DIR);
        let dest_str = dest.to_string_lossy();
        let mut args = vec![
            "sync",
            src.as_str(),
            dest_str.as_ref(),
            "--include",
            "/*/state.json",
        ];
        args.extend(NET_FLAGS);
        match self.run(&args) {
            Err(RcloneError::NotFound) => {
                let _ = fs::remove_dir_all(&dest);
                Ok(())
            }
            other => other.map(drop),
        }
    }

    pub fn push_device(
        &self,
        local_file: &Path,
        remote_sync_root: &str,
        device_id: &str,
    ) -> Result<(), RcloneError> {
        let dest = remote_path(
            remote_sync_root,
            &format!(
                "{}/{device_id}/{}",
                super::format::DEVICES_DIR,
                super::format::STATE_FILE
            ),
        );
        let file_str = local_file.to_string_lossy();
        let mut args = vec!["copyto", file_str.as_ref(), dest.as_str()];
        args.extend(NET_FLAGS);
        self.run(&args).map(drop)
    }

    pub fn copy_dir(&self, from: &str, to: &str) -> Result<(), RcloneError> {
        let mut args = vec![
            "copy",
            from,
            to,
            "--transfers",
            "4",
            "--checkers",
            "4",
            "--no-update-dir-modtime",
        ];
        args.extend(NET_FLAGS);
        self.run(&args).map(drop)
    }
}

pub fn create_args(provider: Provider, s: &ServerConfig) -> Vec<&str> {
    match provider {
        Provider::Drive => vec!["drive", "scope", "drive.file"],
        Provider::Dropbox => vec!["dropbox"],
        Provider::OneDrive => vec!["onedrive"],
        Provider::Box => vec!["box"],
        Provider::Ftp | Provider::Smb => {
            let kind = if provider == Provider::Ftp { "ftp" } else { "smb" };
            let mut args = vec![
                kind,
                "host",
                s.host.trim(),
                "user",
                s.user.trim(),
                "pass",
                s.password.as_str(),
            ];
            if !s.port.trim().is_empty() {
                args.extend(["port", s.port.trim()]);
            }
            args
        }
        Provider::WebDav => {
            let vendor = if s.vendor.trim().is_empty() {
                "other"
            } else {
                s.vendor.trim()
            };
            vec![
                "webdav",
                "url",
                s.host.trim(),
                "vendor",
                vendor,
                "user",
                s.user.trim(),
                "pass",
                s.password.as_str(),
            ]
        }
        Provider::Folder | Provider::Custom => Vec::new(),
    }
}

pub fn remote_path(root: &str, rel: &str) -> String {
    let root = root.trim();
    let rel = rel.trim_matches('/');
    if rel.is_empty() {
        return root.to_owned();
    }
    if root.ends_with(':') || root.ends_with('/') {
        format!("{root}{rel}")
    } else {
        format!("{root}/{rel}")
    }
}

pub fn is_rate_limited(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    e.contains("ratelimit")
        || e.contains("rate limit")
        || e.contains("quota exceeded")
        || e.contains("too many requests")
        || e.contains("error 429")
}

pub fn last_error(stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let pick = lines
        .iter()
        .rev()
        .find(|l| l.contains("ERROR") || l.contains("CRITICAL") || l.starts_with("Error"))
        .or(lines.last());
    let line = pick.copied().unwrap_or("rclone failed");
    let clean = line
        .split_once(" ERROR : ")
        .or_else(|| line.split_once(" CRITICAL: "))
        .map_or(line, |(_, rest)| rest);
    clean.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_paths_and_checksums_parse_cleanly() {
        assert_eq!(remote_path("raesir:", "Raesir"), "raesir:Raesir");
        assert_eq!(
            remote_path("raesir:Raesir", "/Sync/devices/"),
            "raesir:Raesir/Sync/devices"
        );
        let sums = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  rclone-v1.69.1-linux-amd64.zip\n";
        assert_eq!(
            expected_sha256(sums, "rclone-v1.69.1-linux-amd64.zip").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(expected_sha256(sums, "other.zip"), None);
    }

    #[test]
    fn create_args_and_error_extraction() {
        let s = ServerConfig {
            host: "nas.local".into(),
            user: "kitkat".into(),
            password: "secret".into(),
            ..Default::default()
        };
        assert_eq!(
            create_args(Provider::Smb, &s),
            vec!["smb", "host", "nas.local", "user", "kitkat", "pass", "secret"]
        );
        assert_eq!(create_args(Provider::Drive, &s), vec!["drive", "scope", "drive.file"]);
        assert_eq!(
            last_error("2026/12/08 10:00:00 ERROR : access denied\n"),
            "access denied"
        );
        assert!(is_rate_limited("googleapi: Error 429: Too Many Requests"));
    }
}
