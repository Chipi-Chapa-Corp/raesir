use crate::{model::Os, shortcuts};
use minisign_verify::{PublicKey, Signature, StreamVerifier};
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    cmp::Ordering,
    collections::HashMap,
    env, fmt,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
    time::{Duration, Instant},
};

pub const RELEASE_REPOSITORY: &str = "Chipi-Chapa-Corp/raesir";
pub const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/Chipi-Chapa-Corp/raesir/releases/latest";
pub const CHECKSUMS_ASSET: &str = "SHA256SUMS";
pub const CHECKSUMS_SIG_ASSET: &str = "SHA256SUMS.minisig";
const DEFAULT_PUBLIC_KEY: &str = "RWTeiEdWAt82EZS1hXsQ1jqUdc1z5LHt1pN6jEWJ22spMJo5zyBZUa6N";

const MAX_API_BYTES: u64 = 1024 * 1024;
const MAX_SIGNATURE_BYTES: u64 = 16 * 1024;
const MAX_CHECKSUMS_BYTES: u64 = 64 * 1024;
const MAX_BINARY_BYTES: u64 = 512 * 1024 * 1024;

pub fn release_public_key() -> &'static str {
    option_env!("RAESIR_UPDATE_PUBLIC_KEY").unwrap_or(DEFAULT_PUBLIC_KEY)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: String,
}

impl Version {
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
        let text = text.split('+').next().unwrap_or(text);
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) if !pre.is_empty() => (core, pre),
            Some(_) => return None,
            None => (text, ""),
        };
        let mut parts = core.split('.');
        let mut num = || {
            parts
                .next()
                .filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))?
                .parse::<u64>()
                .ok()
        };
        let (major, minor, patch) = (num()?, num()?, num()?);
        if parts.next().is_some() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            pre: pre.to_owned(),
        })
    }

    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("CARGO_PKG_VERSION must be valid semver")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre)?;
        }
        Ok(())
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| cmp_pre(&self.pre, &other.pre))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn cmp_pre(a: &str, b: &str) -> Ordering {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    let mut left = a.split('.');
    let mut right = b.split('.');
    loop {
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(x), Ok(y)) => x.cmp(&y),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisabledReason {
    Flatpak,
    SystemManaged,
    ReadOnly(PathBuf),
    UnsupportedPlatform,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallKind {
    Flatpak,
    LinuxAppImage(PathBuf),
    LinuxBinary(PathBuf),
    WindowsInstaller { exe: PathBuf, install_dir: PathBuf },
    WindowsBinary { exe: PathBuf },
    Unsupported(DisabledReason),
}

impl InstallKind {
    pub fn self_update_allowed(&self) -> bool {
        matches!(
            self,
            Self::LinuxAppImage(_)
                | Self::LinuxBinary(_)
                | Self::WindowsInstaller { .. }
                | Self::WindowsBinary { .. }
        )
    }

    pub fn is_flatpak(&self) -> bool {
        matches!(self, Self::Flatpak)
    }
}

pub fn detect_install_kind() -> InstallKind {
    let appimage = env::var_os("APPIMAGE")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let Ok(exe) = env::current_exe() else {
        return if shortcuts::in_flatpak() {
            InstallKind::Flatpak
        } else {
            InstallKind::Unsupported(DisabledReason::UnsupportedPlatform)
        };
    };
    detect_install_kind_with(
        cfg!(feature = "flatpak"),
        cfg!(target_os = "linux") && Path::new("/.flatpak-info").exists(),
        env::var("FLATPAK_ID").ok().as_deref(),
        Os::host(),
        appimage.as_deref(),
        &exe,
    )
}

pub fn detect_install_kind_with(
    flatpak_feature: bool,
    flatpak_info_exists: bool,
    flatpak_id: Option<&str>,
    os: Os,
    appimage_env: Option<&Path>,
    exe: &Path,
) -> InstallKind {
    if flatpak_feature || shortcuts::is_flatpak_env(flatpak_info_exists, flatpak_id) {
        return InstallKind::Flatpak;
    }
    match os {
        Os::Linux => {
            if let Some(appimage) = appimage_env {
                let path = fs::canonicalize(appimage).unwrap_or_else(|_| appimage.to_path_buf());
                if !path.is_file() {
                    return InstallKind::Unsupported(DisabledReason::SystemManaged);
                }
                let Some(parent) = path.parent() else {
                    return InstallKind::Unsupported(DisabledReason::SystemManaged);
                };
                if !writable_dir(parent) {
                    return InstallKind::Unsupported(DisabledReason::ReadOnly(
                        parent.to_path_buf(),
                    ));
                }
                return InstallKind::LinuxAppImage(path);
            }
            let path = fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
            if is_system_managed_linux_path(&path) {
                return InstallKind::Unsupported(DisabledReason::SystemManaged);
            }
            let Some(parent) = path.parent() else {
                return InstallKind::Unsupported(DisabledReason::SystemManaged);
            };
            if !writable_dir(parent) {
                return InstallKind::Unsupported(DisabledReason::ReadOnly(parent.to_path_buf()));
            }
            InstallKind::LinuxBinary(path)
        }
        Os::Windows => {
            let Some(parent) = exe.parent() else {
                return InstallKind::Unsupported(DisabledReason::SystemManaged);
            };
            if parent.join("Uninstall.exe").is_file() {
                return InstallKind::WindowsInstaller {
                    exe: exe.to_path_buf(),
                    install_dir: parent.to_path_buf(),
                };
            }
            if !writable_dir(parent) {
                return InstallKind::Unsupported(DisabledReason::ReadOnly(parent.to_path_buf()));
            }
            InstallKind::WindowsBinary {
                exe: exe.to_path_buf(),
            }
        }
        Os::Unknown => InstallKind::Unsupported(DisabledReason::UnsupportedPlatform),
    }
}

fn is_system_managed_linux_path(path: &Path) -> bool {
    const SYSTEM_PREFIXES: [&str; 6] = ["/usr", "/bin", "/sbin", "/lib", "/nix", "/app"];
    SYSTEM_PREFIXES
        .iter()
        .any(|prefix| path.starts_with(prefix))
}

fn writable_dir(dir: &Path) -> bool {
    tempfile::Builder::new()
        .prefix(".raesir-write-probe-")
        .tempfile_in(dir)
        .is_ok()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checksums {
    pub list: Asset,
    pub signature: Asset,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proof {
    Checksums(Checksums),
    Signature(Asset),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    pub name: String,
    pub page_url: String,
    pub assets: Vec<Asset>,
    pub checksums: Option<Checksums>,
}

impl Release {
    pub fn parsed_version(&self) -> Option<Version> {
        Version::parse(&self.version)
    }

    pub fn is_newer_than(&self, current: &Version) -> bool {
        self.parsed_version().is_some_and(|v| &v > current)
    }

    pub fn asset_for(&self, kind: &InstallKind) -> Option<(&Asset, Proof)> {
        let asset = match kind {
            InstallKind::Flatpak | InstallKind::Unsupported(_) => return None,
            InstallKind::LinuxAppImage(_) => self.pick_linux_appimage()?,
            InstallKind::LinuxBinary(_) => self.pick_linux_binary()?,
            InstallKind::WindowsInstaller { .. } => self.pick_windows_installer()?,
            InstallKind::WindowsBinary { .. } => self.pick_windows_binary()?,
        };
        let proof = self.proof_for(asset)?;
        Some((asset, proof))
    }

    fn proof_for(&self, asset: &Asset) -> Option<Proof> {
        if let Some(checksums) = &self.checksums {
            return Some(Proof::Checksums(checksums.clone()));
        }
        let sig_name = format!("{}.minisig", asset.name);
        self.assets
            .iter()
            .find(|a| a.name == sig_name)
            .cloned()
            .map(Proof::Signature)
    }

    fn arch_tokens() -> &'static [&'static str] {
        if cfg!(target_arch = "aarch64") {
            &["arm64", "aarch64"]
        } else {
            &["x64", "x86_64", "amd64"]
        }
    }

    fn pick_linux_appimage(&self) -> Option<&Asset> {
        let arches = Self::arch_tokens();
        for arch in arches {
            for exact in [
                format!("raesir-linux-{arch}.AppImage"),
                format!("Raesir-{arch}.AppImage"),
                format!("raesir-{arch}.AppImage"),
            ] {
                if let Some(a) = self.assets.iter().find(|a| a.name == exact) {
                    return Some(a);
                }
            }
        }
        self.assets.iter().find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.starts_with("raesir")
                && lower.ends_with(".appimage")
                && arches.iter().any(|arch| lower.contains(arch))
        })
    }

    fn pick_linux_binary(&self) -> Option<&Asset> {
        let arches = Self::arch_tokens();
        for arch in arches {
            for exact in [
                format!("raesir-linux-{arch}"),
                format!("raesir-linux-{arch}.bin"),
            ] {
                if let Some(a) = self.assets.iter().find(|a| a.name == exact) {
                    return Some(a);
                }
            }
        }
        None
    }

    fn pick_windows_installer(&self) -> Option<&Asset> {
        let arches = Self::arch_tokens();
        for arch in arches {
            let exact = format!("raesir-windows-{arch}-setup.exe");
            if let Some(a) = self.assets.iter().find(|a| a.name == exact) {
                return Some(a);
            }
        }
        self.assets.iter().find(|a| {
            let lower = a.name.to_ascii_lowercase();
            lower.starts_with("raesir-windows-")
                && lower.ends_with("-setup.exe")
                && arches.iter().any(|arch| lower.contains(arch))
        })
    }

    fn pick_windows_binary(&self) -> Option<&Asset> {
        let arches = Self::arch_tokens();
        for arch in arches {
            let exact = format!("raesir-windows-{arch}.exe");
            if let Some(a) = self.assets.iter().find(|a| a.name == exact) {
                return Some(a);
            }
        }
        self.pick_windows_installer()
    }
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

pub fn parse_github_release(json: &str) -> Result<Release, String> {
    let parsed: GhRelease =
        serde_json::from_str(json).map_err(|e| format!("Invalid GitHub release payload: {e}"))?;
    if parsed.draft || parsed.prerelease {
        return Err("Latest release is a draft or prerelease".into());
    }
    let version = Version::parse(&parsed.tag_name)
        .ok_or_else(|| format!("Unsupported release tag {:?}", parsed.tag_name))?;
    let assets: Vec<Asset> = parsed
        .assets
        .into_iter()
        .map(|a| Asset {
            name: a.name,
            url: a.browser_download_url,
            size: a.size,
        })
        .collect();
    let checksums = assets
        .iter()
        .find(|a| a.name == CHECKSUMS_ASSET)
        .cloned()
        .zip(
            assets
                .iter()
                .find(|a| a.name == CHECKSUMS_SIG_ASSET)
                .cloned(),
        )
        .map(|(list, signature)| Checksums { list, signature });
    Ok(Release {
        version: version.to_string(),
        name: parsed
            .name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| format!("Raesir {}", parsed.tag_name)),
        page_url: parsed.html_url,
        assets,
        checksums,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheck {
    Disabled(DisabledReason),
    UpToDate,
    NotModified,
    Available {
        release: Release,
        etag: Option<String>,
    },
}

pub fn check_for_update(
    kind: &InstallKind,
    current: &Version,
    etag: Option<&str>,
) -> Result<UpdateCheck, String> {
    check_for_update_at(kind, current, LATEST_RELEASE_API, etag, true)
}

pub fn check_for_update_at(
    kind: &InstallKind,
    current: &Version,
    api_url: &str,
    etag: Option<&str>,
    https_only: bool,
) -> Result<UpdateCheck, String> {
    match kind {
        InstallKind::Flatpak => return Ok(UpdateCheck::Disabled(DisabledReason::Flatpak)),
        InstallKind::Unsupported(reason) => return Ok(UpdateCheck::Disabled(reason.clone())),
        _ => {}
    }
    if crate::http::network_disabled() || env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return Ok(UpdateCheck::UpToDate);
    }
    let http = if https_only {
        crate::http::https_only()?
    } else {
        crate::http::client()?
    };
    let mut req = http
        .get(api_url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .timeout(Duration::from_secs(20));
    if let Some(etag) = etag.filter(|e| !e.is_empty()) {
        req = req.header("If-None-Match", etag);
    }
    let response = req
        .send()
        .map_err(|e| format!("Could not check for Raesir updates: {e}"))?;
    if response.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(UpdateCheck::NotModified);
    }
    let response = response
        .error_for_status()
        .map_err(|e| format!("GitHub update check failed: {e}"))?;
    let next_etag = response
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let body = crate::util::read_limited_text(response, MAX_API_BYTES)
        .map_err(|e| format!("Could not read update metadata: {e}"))?
        .ok_or("Update metadata exceeds size limit")?;
    let release = parse_github_release(&body)?;
    if !release.is_newer_than(current) || release.asset_for(kind).is_none() {
        return Ok(UpdateCheck::UpToDate);
    }
    Ok(UpdateCheck::Available {
        release,
        etag: next_etag,
    })
}

pub fn parse_sha256_hex(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

pub fn parse_sha256_sums(text: &str) -> HashMap<String, [u8; 32]> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let Some((hex, rest)) = line.trim_end().split_once(' ') else {
            continue;
        };
        let name = rest.trim_start_matches(' ');
        let name = name.strip_prefix('*').unwrap_or(name);
        let name = name.strip_prefix("./").unwrap_or(name);
        if !name.is_empty()
            && let Some(hash) = parse_sha256_hex(hex)
        {
            map.insert(name.to_owned(), hash);
        }
    }
    map
}

pub fn check_trusted_comment(
    signature: &Signature,
    expected_version: &str,
    expected_file: Option<&str>,
) -> Result<(), String> {
    let comment = signature.trusted_comment();
    let wanted_version = format!("version:{expected_version}");
    if !comment.split_whitespace().any(|tok| tok == wanted_version) {
        return Err(format!(
            "Release signature is for another version ({comment:?})"
        ));
    }
    if let Some(expected_file) = expected_file
        && let Some(signed_file) = comment
            .split_whitespace()
            .find_map(|tok| tok.strip_prefix("file:"))
        && signed_file != expected_file
    {
        return Err(format!(
            "Release signature names {signed_file:?} instead of {expected_file:?}"
        ));
    }
    Ok(())
}

pub fn verify_checksums_text(
    sums_text: &str,
    sig_text: &str,
    public_key: &str,
    expected_version: &str,
) -> Result<HashMap<String, [u8; 32]>, String> {
    let key = PublicKey::from_base64(public_key)
        .map_err(|e| format!("Invalid release signing key: {e}"))?;
    let sig = Signature::decode(sig_text)
        .map_err(|e| format!("Invalid checksums signature: {e}"))?;
    check_trusted_comment(&sig, expected_version, Some(CHECKSUMS_ASSET))?;
    key.verify(sums_text.as_bytes(), &sig, false)
        .map_err(|_| "SHA256SUMS failed signature verification".to_owned())?;
    Ok(parse_sha256_sums(sums_text))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: u64,
}

impl DownloadProgress {
    pub fn percent(&self) -> Option<u8> {
        (self.total > 0).then(|| ((self.downloaded as f64 / self.total as f64) * 100.).min(100.) as u8)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    Cancelled,
    Failed(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => write!(f, "Update cancelled"),
            Self::Failed(msg) => write!(f, "{msg}"),
        }
    }
}

impl From<String> for UpdateError {
    fn from(value: String) -> Self {
        Self::Failed(value)
    }
}

enum ExpectedProof {
    Sha256([u8; 32]),
    Signature(Signature),
}

enum StreamCheck<'a> {
    Sha256(Sha256, &'a [u8; 32]),
    Signature(Box<StreamVerifier<'a>>),
}

impl<'a> StreamCheck<'a> {
    fn new(key: &'a PublicKey, expected: &'a ExpectedProof) -> Result<Self, UpdateError> {
        Ok(match expected {
            ExpectedProof::Sha256(hash) => Self::Sha256(Sha256::new(), hash),
            ExpectedProof::Signature(sig) => Self::Signature(Box::new(
                key.verify_stream(sig)
                    .map_err(|e| UpdateError::Failed(format!("Signature key mismatch: {e}")))?,
            )),
        })
    }

    fn update(&mut self, chunk: &[u8]) {
        match self {
            Self::Sha256(hasher, _) => hasher.update(chunk),
            Self::Signature(verifier) => verifier.update(chunk),
        }
    }

    fn finalize(self) -> Result<(), UpdateError> {
        let valid = match self {
            Self::Sha256(hasher, expected) => hasher.finalize().as_slice() == expected.as_slice(),
            Self::Signature(mut verifier) => verifier.finalize().is_ok(),
        };
        if valid {
            Ok(())
        } else {
            Err(UpdateError::Failed(
                "Downloaded release failed cryptographic verification".into(),
            ))
        }
    }
}

fn fetch_text(http: &Client, url: &str, limit: u64) -> Result<String, UpdateError> {
    let response = http
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|e| UpdateError::Failed(format!("Could not fetch {url}: {e}")))?;
    crate::util::read_limited_text(response, limit)
        .map_err(|e| UpdateError::Failed(format!("Could not read {url}: {e}")))?
        .ok_or_else(|| UpdateError::Failed(format!("{url} exceeded size limit")))
}

fn resolve_proof(
    http: &Client,
    asset: &Asset,
    proof: &Proof,
    version: &str,
    public_key: &str,
) -> Result<ExpectedProof, UpdateError> {
    match proof {
        Proof::Checksums(Checksums { list, signature }) => {
            let sig_text = fetch_text(http, &signature.url, MAX_SIGNATURE_BYTES)?;
            let sums_text = fetch_text(http, &list.url, MAX_CHECKSUMS_BYTES)?;
            let sums = verify_checksums_text(&sums_text, &sig_text, public_key, version)?;
            sums.get(&asset.name)
                .copied()
                .map(ExpectedProof::Sha256)
                .ok_or_else(|| {
                    UpdateError::Failed(format!("SHA256SUMS does not list {}", asset.name))
                })
        }
        Proof::Signature(sig_asset) => {
            let sig_text = fetch_text(http, &sig_asset.url, MAX_SIGNATURE_BYTES)?;
            let sig = Signature::decode(&sig_text)
                .map_err(|e| UpdateError::Failed(format!("Invalid release signature: {e}")))?;
            check_trusted_comment(&sig, version, Some(&asset.name))?;
            Ok(ExpectedProof::Signature(sig))
        }
    }
}

fn download_verified(
    http: &Client,
    url: &str,
    expected_size: u64,
    dest: &Path,
    key: &PublicKey,
    expected: &ExpectedProof,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> Result<(), UpdateError> {
    let mut check = StreamCheck::new(key, expected)?;
    let mut response = http
        .get(url)
        .timeout(Duration::from_secs(300))
        .send()
        .and_then(reqwest::blocking::Response::error_for_status)
        .map_err(|e| UpdateError::Failed(format!("Download failed: {e}")))?;
    let total = response
        .content_length()
        .filter(|&len| len > 0)
        .unwrap_or(expected_size);
    if total > MAX_BINARY_BYTES {
        return Err(UpdateError::Failed(
            "Release binary exceeds download size limit".into(),
        ));
    }
    let mut file = File::create(dest)
        .map_err(|e| UpdateError::Failed(format!("Could not create {}: {e}", dest.display())))?;
    let mut buf = vec![0u8; 128 * 1024];
    let mut downloaded = 0u64;
    let mut last_report = Instant::now() - Duration::from_secs(1);
    on_progress(DownloadProgress { downloaded: 0, total });
    loop {
        if cancel.load(AtomicOrdering::Relaxed) {
            return Err(UpdateError::Cancelled);
        }
        let n = response
            .read(&mut buf)
            .map_err(|e| UpdateError::Failed(format!("Download interrupted: {e}")))?;
        if n == 0 {
            break;
        }
        downloaded += n as u64;
        if downloaded > MAX_BINARY_BYTES {
            return Err(UpdateError::Failed(
                "Release binary exceeds download size limit".into(),
            ));
        }
        file.write_all(&buf[..n])
            .map_err(|e| UpdateError::Failed(format!("Could not write update: {e}")))?;
        check.update(&buf[..n]);
        if last_report.elapsed() >= Duration::from_millis(120) {
            last_report = Instant::now();
            on_progress(DownloadProgress { downloaded, total });
        }
    }
    if total > 0 && downloaded != total {
        return Err(UpdateError::Failed(format!(
            "Download stopped after {downloaded} of {total} bytes"
        )));
    }
    check.finalize()?;
    file.sync_all()
        .map_err(|e| UpdateError::Failed(format!("Could not flush update: {e}")))?;
    on_progress(DownloadProgress {
        downloaded,
        total: downloaded,
    });
    Ok(())
}

fn verify_binary_magic(path: &Path, kind: &InstallKind) -> Result<(), UpdateError> {
    let mut head = [0u8; 11];
    let mut file = File::open(path)
        .map_err(|e| UpdateError::Failed(format!("Could not inspect download: {e}")))?;
    let n = file
        .read(&mut head)
        .map_err(|e| UpdateError::Failed(format!("Could not inspect download: {e}")))?;
    let valid = match kind {
        InstallKind::LinuxAppImage(_) => n >= 11 && &head[..4] == b"\x7fELF" && &head[8..11] == b"AI\x02",
        InstallKind::LinuxBinary(_) => n >= 4 && &head[..4] == b"\x7fELF",
        InstallKind::WindowsInstaller { .. } | InstallKind::WindowsBinary { .. } => {
            n >= 2 && &head[..2] == b"MZ"
        }
        InstallKind::Flatpak | InstallKind::Unsupported(_) => false,
    };
    if valid {
        Ok(())
    } else {
        Err(UpdateError::Failed(
            "Downloaded release has an unexpected binary format".into(),
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreparedUpdate {
    RelaunchBinary(PathBuf),
    RunWindowsInstaller {
        installer: PathBuf,
        install_dir: PathBuf,
        relaunch_exe: PathBuf,
    },
}

pub fn stage_and_apply_update(
    release: &Release,
    kind: &InstallKind,
    cache_dir: &Path,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> Result<PreparedUpdate, UpdateError> {
    stage_and_apply_update_with(
        release,
        kind,
        cache_dir,
        release_public_key(),
        true,
        cancel,
        on_progress,
    )
}

pub fn stage_and_apply_update_with(
    release: &Release,
    kind: &InstallKind,
    cache_dir: &Path,
    public_key: &str,
    https_only: bool,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(DownloadProgress),
) -> Result<PreparedUpdate, UpdateError> {
    if !kind.self_update_allowed() {
        return Err(UpdateError::Failed(
            "In-app updates are only supported for binary installations".into(),
        ));
    }
    let (asset, proof) = release
        .asset_for(kind)
        .ok_or_else(|| UpdateError::Failed("Release has no signed binary for this install".into()))?;
    let key = PublicKey::from_base64(public_key)
        .map_err(|e| UpdateError::Failed(format!("Invalid release signing key: {e}")))?;
    let http = if https_only {
        crate::http::https_only().map_err(UpdateError::Failed)?
    } else {
        crate::http::client().map_err(UpdateError::Failed)?
    };
    let expected = resolve_proof(http, asset, &proof, &release.version, public_key)?;

    match kind {
        InstallKind::LinuxAppImage(target) | InstallKind::LinuxBinary(target) => {
            let staging = staging_path(target);
            let _ = fs::remove_file(&staging);
            let result = download_verified(
                http,
                &asset.url,
                asset.size,
                &staging,
                &key,
                &expected,
                cancel,
                on_progress,
            )
            .and_then(|()| verify_binary_magic(&staging, kind))
            .and_then(|()| atomic_swap_unix(&staging, target));
            if result.is_err() {
                let _ = fs::remove_file(&staging);
            }
            result?;
            Ok(PreparedUpdate::RelaunchBinary(target.clone()))
        }
        InstallKind::WindowsInstaller { exe, install_dir } => {
            if asset.name.is_empty()
                || asset.name.contains(['/', '\\'])
                || asset.name.starts_with('.')
            {
                return Err(UpdateError::Failed(format!(
                    "Invalid installer asset name {:?}",
                    asset.name
                )));
            }
            let updates_dir = cache_dir.join("updates");
            fs::create_dir_all(&updates_dir).map_err(|e| {
                UpdateError::Failed(format!("Could not create {}: {e}", updates_dir.display()))
            })?;
            let final_path = updates_dir.join(&asset.name);
            let part = updates_dir.join(format!(".{}.part", asset.name));
            let _ = fs::remove_file(&part);
            let result = download_verified(
                http,
                &asset.url,
                asset.size,
                &part,
                &key,
                &expected,
                cancel,
                on_progress,
            )
            .and_then(|()| verify_binary_magic(&part, kind))
            .and_then(|()| {
                fs::rename(&part, &final_path).map_err(|e| {
                    UpdateError::Failed(format!("Could not finalize installer download: {e}"))
                })
            });
            if result.is_err() {
                let _ = fs::remove_file(&part);
            }
            result?;
            Ok(PreparedUpdate::RunWindowsInstaller {
                installer: final_path,
                install_dir: install_dir.clone(),
                relaunch_exe: exe.clone(),
            })
        }
        InstallKind::WindowsBinary { exe } => {
            let staging = staging_path(exe);
            let _ = fs::remove_file(&staging);
            let result = download_verified(
                http,
                &asset.url,
                asset.size,
                &staging,
                &key,
                &expected,
                cancel,
                on_progress,
            )
            .and_then(|()| verify_binary_magic(&staging, kind))
            .and_then(|()| swap_windows_binary(&staging, exe));
            if result.is_err() {
                let _ = fs::remove_file(&staging);
            }
            result?;
            Ok(PreparedUpdate::RelaunchBinary(exe.clone()))
        }
        InstallKind::Flatpak | InstallKind::Unsupported(_) => unreachable!(),
    }
}

pub fn staging_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "raesir".into());
    target.with_file_name(format!(".{name}.update"))
}

pub fn sweep_stale_files(kind: &InstallKind) {
    match kind {
        InstallKind::LinuxAppImage(target) | InstallKind::LinuxBinary(target) => {
            let _ = fs::remove_file(staging_path(target));
        }
        InstallKind::WindowsBinary { exe } => {
            let _ = fs::remove_file(staging_path(exe));
            let _ = fs::remove_file(old_backup_path(exe));
        }
        _ => {}
    }
}

fn old_backup_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "raesir.exe".into());
    target.with_file_name(format!("{name}.old"))
}

fn atomic_swap_unix(staging: &Path, target: &Path) -> Result<(), UpdateError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(target)
            .ok()
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0o755)
            | 0o700;
        fs::set_permissions(staging, fs::Permissions::from_mode(mode))
            .map_err(|e| UpdateError::Failed(format!("Could not mark update executable: {e}")))?;
    }
    fs::rename(staging, target).map_err(|e| {
        UpdateError::Failed(format!("Could not replace {}: {e}", target.display()))
    })?;
    if let Some(parent) = target.parent()
        && let Ok(dir) = File::open(parent)
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

fn swap_windows_binary(staging: &Path, target: &Path) -> Result<(), UpdateError> {
    let backup = old_backup_path(target);
    let _ = fs::remove_file(&backup);
    fs::rename(target, &backup).map_err(|e| {
        UpdateError::Failed(format!("Could not move current executable aside: {e}"))
    })?;
    if let Err(err) = fs::rename(staging, target) {
        let _ = fs::rename(&backup, target);
        return Err(UpdateError::Failed(format!(
            "Could not replace {}: {err}",
            target.display()
        )));
    }
    Ok(())
}

pub fn launch_prepared_update(prepared: &PreparedUpdate) -> io::Result<u32> {
    match prepared {
        PreparedUpdate::RelaunchBinary(binary) => relaunch_detached(binary, &[]),
        PreparedUpdate::RunWindowsInstaller {
            installer,
            install_dir,
            relaunch_exe,
        } => {
            #[cfg(windows)]
            {
                let pid = std::process::id();
                let script = format!(
                    "while (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{ Start-Sleep -Milliseconds 200 }}; \
                     $p = Start-Process -FilePath '{}' -ArgumentList '/S','/D={}' -Wait -PassThru; \
                     if ($p.ExitCode -eq 0 -and (Test-Path '{}')) {{ Start-Process -FilePath '{}' }}",
                    ps_quote(installer),
                    ps_quote(install_dir),
                    ps_quote(relaunch_exe),
                    ps_quote(relaunch_exe),
                );
                relaunch_detached(
                    Path::new("powershell.exe"),
                    &[
                        "-NoProfile".into(),
                        "-NonInteractive".into(),
                        "-WindowStyle".into(),
                        "Hidden".into(),
                        "-Command".into(),
                        script,
                    ],
                )
            }
            #[cfg(not(windows))]
            {
                let _ = (installer, install_dir, relaunch_exe);
                Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "Windows installer relaunch is only supported on Windows",
                ))
            }
        }
    }
}

#[cfg(windows)]
fn ps_quote(path: &Path) -> String {
    path.to_string_lossy().replace('\'', "''")
}

pub fn relaunch_detached(program: &Path, args: &[String]) -> io::Result<u32> {
    #[cfg(target_os = "linux")]
    mark_fds_cloexec();
    let home = crate::platform::home()
        .filter(|h| h.is_dir())
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "." } else { "/" }));
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED: u32 = 0x0000_0008 | 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        cmd.creation_flags(DETACHED | CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB);
        match cmd.spawn() {
            Err(e) if e.raw_os_error() == Some(5) => {
                cmd.creation_flags(DETACHED | CREATE_NO_WINDOW);
            }
            other => return other.map(|child| child.id()),
        }
    }
    cmd.spawn().map(|child| child.id())
}

#[cfg(target_os = "linux")]
fn mark_fds_cloexec() {
    let Ok(entries) = fs::read_dir("/proc/self/fd") else {
        return;
    };
    for fd in entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<libc::c_int>().ok())
    {
        if fd <= 2 {
            continue;
        }
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags >= 0 {
                libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::Arc,
    };

    const TEST_PUB_KEY: &str = "RWR/jNOeIEjat3upwVl+zaMONfo1hR2VXvsec74FDRfDJ+DNvqDoR28k";
    const WRONG_PUB_KEY: &str = "RWTaa5ixs1wnWQnLfv3embjWWSoQBwAhQ2qqxs8pV8b+mdhaDhjShRqY";
    const TEST_SUMS: &str = "\
12c3acb14816f52623e23ecd7bce33bf6e4d9aff4b4cb5cd3a584831ac171c36  raesir-linux-x64.AppImage\n\
af340999b3c5a2c7476f788197d6d4df2bbebcc22802b8c945997227a51184f0 *raesir-windows-x64-setup.exe\n";
    const SIG_APP_030: &str = "\
untrusted comment: signature from minisign secret key\n\
RUR/jNOeIEjat7su5XfvYYvbH15V4kT9l+N+DAQG6lwT6CQw4iXp4CdppWabB0q3KaE1ClY0jLGopcysvWN7+9hYeaMLip7rxw4=\n\
trusted comment: version:0.3.0 file:raesir-linux-x64.AppImage\n\
qnHY1kQ1OUwo8Nm2ye1ho4SvQr2HYd0MV1f6Tjn1FkdEwRzMlzvj9iNOWTV74OIxSMHcge1LfP+AvMvfVDvWBg==\n";
    const SIG_APP_020: &str = "\
untrusted comment: signature from minisign secret key\n\
RUR/jNOeIEjat7su5XfvYYvbH15V4kT9l+N+DAQG6lwT6CQw4iXp4CdppWabB0q3KaE1ClY0jLGopcysvWN7+9hYeaMLip7rxw4=\n\
trusted comment: version:0.2.0 file:raesir-linux-x64.AppImage\n\
0HIzs/d4iBz7fV/wrBg0Iyi/pmXkf5vVx3PxufPS3BvVlYKEhv3ZVk3QeurTSJwomkjUKW9btiZTS56jUJxvDg==\n";
    const SIG_SUMS_030: &str = "\
untrusted comment: signature from minisign secret key\n\
RUR/jNOeIEjatyKGlsoYNrr2yTmNaPHVJZR/spbzUmFppd93kp9Wpjf4icDQ5Zmgyz8ltgkrQV3PhRKfcuOSNpoJ950VBWKJQg4=\n\
trusted comment: version:0.3.0 file:SHA256SUMS\n\
EZdYaWIl8Yp1urnELxIgNAoT/JTMxm7ypdwI/oP6wligzqcUnQlRJLZJ7WqZUDH/F2ZBGERiSlK442UodhhgAA==\n";

    fn test_appimage_blob() -> Vec<u8> {
        let mut blob = b"\x7fELF\x02\x01\x01\x00AI\x02".to_vec();
        blob.extend((0u32..4096).map(|i| ((i * 7) % 251) as u8));
        blob
    }

    fn test_windows_blob() -> Vec<u8> {
        let mut blob = b"MZ\x90\x00".to_vec();
        blob.extend((0u32..4096).map(|i| ((i * 11) % 251) as u8));
        blob
    }

    fn serve_files(files: Vec<(String, Vec<u8>)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let files = Arc::new(files);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let files = files.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() {
                        return;
                    }
                    loop {
                        let mut hdr = String::new();
                        if reader.read_line(&mut hdr).is_err() || hdr == "\r\n" || hdr.is_empty() {
                            break;
                        }
                    }
                    let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    match files.iter().find(|(p, _)| *p == path) {
                        Some((_, body)) => {
                            let _ = write!(
                                stream,
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(body);
                        }
                        None => {
                            let _ = write!(
                                stream,
                                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                        }
                    }
                });
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn semver_parsing_and_ordering() {
        let v = |s: &str| Version::parse(s).unwrap();
        assert_eq!(
            v("v0.3.0"),
            Version {
                major: 0,
                minor: 3,
                patch: 0,
                pre: String::new()
            }
        );
        assert_eq!(v("1.2.3-rc.1+build.42").pre, "rc.1");
        assert_eq!(v("v1.0.0"), v("1.0.0+meta"));
        for bad in ["", "v", "1.2", "1.2.3.4", "1.2.x", "1.2.3-", "nightly", "1..3"] {
            assert_eq!(Version::parse(bad), None, "{bad:?}");
        }
        let ordered = [
            "0.2.0-alpha",
            "0.2.0-alpha.1",
            "0.2.0-beta.2",
            "0.2.0-beta.11",
            "0.2.0",
            "0.2.1",
            "0.2.10",
            "0.3.0",
            "1.0.0",
        ];
        for pair in ordered.windows(2) {
            assert!(v(pair[0]) < v(pair[1]), "{} < {}", pair[0], pair[1]);
        }
    }

    #[test]
    fn strict_flatpak_guard_disables_all_update_checks() {
        let dir = tempfile::tempdir().unwrap();
        let appimage = dir.path().join("raesir-linux-x64.AppImage");
        fs::write(&appimage, test_appimage_blob()).unwrap();

        // Compile-time feature flag disables updates even if $APPIMAGE is set.
        assert_eq!(
            detect_install_kind_with(true, false, None, Os::Linux, Some(&appimage), &appimage),
            InstallKind::Flatpak
        );
        // Runtime /.flatpak-info disables updates.
        assert_eq!(
            detect_install_kind_with(false, true, None, Os::Linux, Some(&appimage), &appimage),
            InstallKind::Flatpak
        );
        // Runtime FLATPAK_ID disables updates.
        assert_eq!(
            detect_install_kind_with(
                false,
                false,
                Some("com.chipichapa.raesir"),
                Os::Linux,
                Some(&appimage),
                &appimage
            ),
            InstallKind::Flatpak
        );
        // Empty FLATPAK_ID does NOT trigger false positive.
        assert!(matches!(
            detect_install_kind_with(false, false, Some(""), Os::Linux, Some(&appimage), &appimage),
            InstallKind::LinuxAppImage(_)
        ));
        // System package under /usr/bin is not self-updated.
        assert_eq!(
            detect_install_kind_with(
                false,
                false,
                None,
                Os::Linux,
                None,
                Path::new("/usr/bin/raesir")
            ),
            InstallKind::Unsupported(DisabledReason::SystemManaged)
        );
        // Check returns Disabled(Flatpak) immediately without touching network.
        let check = check_for_update_at(
            &InstallKind::Flatpak,
            &Version::parse("0.2.0").unwrap(),
            "http://127.0.0.1:1/unreachable",
            None,
            false,
        )
        .unwrap();
        assert_eq!(check, UpdateCheck::Disabled(DisabledReason::Flatpak));
        #[cfg(feature = "flatpak")]
        assert_eq!(detect_install_kind(), InstallKind::Flatpak);
    }

    #[test]
    fn release_parsing_selects_signed_binary_assets_and_rejects_unsigned() {
        let make_json = |tag: &str, assets: &[&str]| {
            let list: Vec<_> = assets
                .iter()
                .map(|n| {
                    serde_json::json!({
                        "name": n,
                        "browser_download_url": format!("https://example.invalid/{n}"),
                        "size": 100
                    })
                })
                .collect();
            serde_json::json!({
                "tag_name": tag,
                "name": format!("Raesir {tag}"),
                "html_url": format!("https://github.com/{RELEASE_REPOSITORY}/releases/tag/{tag}"),
                "draft": false,
                "prerelease": false,
                "assets": list
            })
            .to_string()
        };

        let signed = parse_github_release(&make_json(
            "v0.3.0",
            &[
                "raesir-linux-x64.flatpak",
                "raesir-linux-x64.AppImage",
                "raesir-windows-x64-setup.exe",
                "SHA256SUMS",
                "SHA256SUMS.minisig",
            ],
        ))
        .unwrap();
        assert!(signed.is_newer_than(&Version::parse("0.2.0").unwrap()));
        assert!(!signed.is_newer_than(&Version::parse("0.3.0").unwrap()));

        let appimage_kind = InstallKind::LinuxAppImage(PathBuf::from("/tmp/Raesir.AppImage"));
        let win_kind = InstallKind::WindowsInstaller {
            exe: PathBuf::from(r"C:\Raesir\raesir.exe"),
            install_dir: PathBuf::from(r"C:\Raesir"),
        };
        assert_eq!(signed.asset_for(&InstallKind::Flatpak), None);
        if cfg!(target_arch = "x86_64") {
            let (asset, proof) = signed.asset_for(&appimage_kind).unwrap();
            assert_eq!(asset.name, "raesir-linux-x64.AppImage");
            assert!(matches!(proof, Proof::Checksums(_)));

            let (win_asset, win_proof) = signed.asset_for(&win_kind).unwrap();
            assert_eq!(win_asset.name, "raesir-windows-x64-setup.exe");
            assert!(matches!(win_proof, Proof::Checksums(_)));
        }

        // Unsigned release (no SHA256SUMS.minisig and no per-file .minisig) is rejected.
        let unsigned = parse_github_release(&make_json(
            "v0.3.0",
            &["raesir-linux-x64.AppImage", "SHA256SUMS"],
        ))
        .unwrap();
        assert!(unsigned.asset_for(&appimage_kind).is_none());
    }

    #[test]
    fn verifies_signed_sha256sums_and_installs_appimage_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("raesir-linux-x64.AppImage");
        fs::write(&target, b"old-version").unwrap();
        let data = test_appimage_blob();
        let base = serve_files(vec![
            ("/raesir-linux-x64.AppImage".into(), data.clone()),
            ("/SHA256SUMS".into(), TEST_SUMS.as_bytes().to_vec()),
            (
                "/SHA256SUMS.minisig".into(),
                SIG_SUMS_030.as_bytes().to_vec(),
            ),
        ]);
        let release = Release {
            version: "0.3.0".into(),
            name: "Raesir 0.3.0".into(),
            page_url: String::new(),
            assets: vec![Asset {
                name: "raesir-linux-x64.AppImage".into(),
                url: format!("{base}/raesir-linux-x64.AppImage"),
                size: data.len() as u64,
            }],
            checksums: Some(Checksums {
                list: Asset {
                    name: CHECKSUMS_ASSET.into(),
                    url: format!("{base}/SHA256SUMS"),
                    size: TEST_SUMS.len() as u64,
                },
                signature: Asset {
                    name: CHECKSUMS_SIG_ASSET.into(),
                    url: format!("{base}/SHA256SUMS.minisig"),
                    size: SIG_SUMS_030.len() as u64,
                },
            }),
        };
        let kind = InstallKind::LinuxAppImage(target.clone());
        let mut last = DownloadProgress::default();
        let prepared = stage_and_apply_update_with(
            &release,
            &kind,
            dir.path(),
            TEST_PUB_KEY,
            false,
            &AtomicBool::new(false),
            &mut |p| last = p,
        )
        .unwrap();
        assert_eq!(prepared, PreparedUpdate::RelaunchBinary(target.clone()));
        assert_eq!(fs::read(&target).unwrap(), data);
        assert_eq!(last.percent(), Some(100));
        assert!(!staging_path(&target).exists());
    }

    #[test]
    fn verifies_per_file_minisig_and_rejects_tampering_downgrades_and_wrong_keys() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("raesir-linux-x64.AppImage");
        fs::write(&target, b"old-version").unwrap();
        let data = test_appimage_blob();
        let mut tampered = data.clone();
        tampered[200] ^= 0xFF;

        let base = serve_files(vec![
            ("/good/raesir-linux-x64.AppImage".into(), data.clone()),
            (
                "/good/raesir-linux-x64.AppImage.minisig".into(),
                SIG_APP_030.as_bytes().to_vec(),
            ),
            ("/tampered/raesir-linux-x64.AppImage".into(), tampered),
            (
                "/tampered/raesir-linux-x64.AppImage.minisig".into(),
                SIG_APP_030.as_bytes().to_vec(),
            ),
            ("/replay/raesir-linux-x64.AppImage".into(), data.clone()),
            (
                "/replay/raesir-linux-x64.AppImage.minisig".into(),
                SIG_APP_020.as_bytes().to_vec(),
            ),
        ]);
        let make_rel = |prefix: &str, version: &str| Release {
            version: version.into(),
            name: format!("Raesir {version}"),
            page_url: String::new(),
            assets: vec![
                Asset {
                    name: "raesir-linux-x64.AppImage".into(),
                    url: format!("{base}/{prefix}/raesir-linux-x64.AppImage"),
                    size: data.len() as u64,
                },
                Asset {
                    name: "raesir-linux-x64.AppImage.minisig".into(),
                    url: format!("{base}/{prefix}/raesir-linux-x64.AppImage.minisig"),
                    size: 0,
                },
            ],
            checksums: None,
        };
        let kind = InstallKind::LinuxAppImage(target.clone());
        let no = AtomicBool::new(false);

        // Tampered file fails verification and leaves old file intact.
        let err = stage_and_apply_update_with(
            &make_rel("tampered", "0.3.0"),
            &kind,
            dir.path(),
            TEST_PUB_KEY,
            false,
            &no,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("verification"), "{err}");
        assert_eq!(fs::read(&target).unwrap(), b"old-version");

        // Replay of genuine 0.2.0 signature claimed as 0.3.0 is rejected.
        let err = stage_and_apply_update_with(
            &make_rel("replay", "0.3.0"),
            &kind,
            dir.path(),
            TEST_PUB_KEY,
            false,
            &no,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("another version"), "{err}");

        // Wrong public key is rejected.
        let err = stage_and_apply_update_with(
            &make_rel("good", "0.3.0"),
            &kind,
            dir.path(),
            WRONG_PUB_KEY,
            false,
            &no,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("key mismatch"), "{err}");

        // Valid per-file signature succeeds.
        stage_and_apply_update_with(
            &make_rel("good", "0.3.0"),
            &kind,
            dir.path(),
            TEST_PUB_KEY,
            false,
            &no,
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(fs::read(&target).unwrap(), data);
    }

    #[test]
    fn stages_signed_windows_installer_from_sha256sums() {
        let dir = tempfile::tempdir().unwrap();
        let data = test_windows_blob();
        let base = serve_files(vec![
            ("/raesir-windows-x64-setup.exe".into(), data.clone()),
            ("/SHA256SUMS".into(), TEST_SUMS.as_bytes().to_vec()),
            (
                "/SHA256SUMS.minisig".into(),
                SIG_SUMS_030.as_bytes().to_vec(),
            ),
        ]);
        let release = Release {
            version: "0.3.0".into(),
            name: "Raesir 0.3.0".into(),
            page_url: String::new(),
            assets: vec![Asset {
                name: "raesir-windows-x64-setup.exe".into(),
                url: format!("{base}/raesir-windows-x64-setup.exe"),
                size: data.len() as u64,
            }],
            checksums: Some(Checksums {
                list: Asset {
                    name: CHECKSUMS_ASSET.into(),
                    url: format!("{base}/SHA256SUMS"),
                    size: TEST_SUMS.len() as u64,
                },
                signature: Asset {
                    name: CHECKSUMS_SIG_ASSET.into(),
                    url: format!("{base}/SHA256SUMS.minisig"),
                    size: SIG_SUMS_030.len() as u64,
                },
            }),
        };
        let kind = InstallKind::WindowsInstaller {
            exe: dir.path().join("raesir.exe"),
            install_dir: dir.path().to_path_buf(),
        };
        let prepared = stage_and_apply_update_with(
            &release,
            &kind,
            dir.path(),
            TEST_PUB_KEY,
            false,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
        match prepared {
            PreparedUpdate::RunWindowsInstaller { installer, .. } => {
                assert_eq!(fs::read(&installer).unwrap(), data);
            }
            other => panic!("unexpected result: {other:?}"),
        }
    }

    #[test]
    fn rejects_tampered_sha256sums_file() {
        let edited = TEST_SUMS.replacen("12c3", "12c4", 1);
        let err = verify_checksums_text(&edited, SIG_SUMS_030, TEST_PUB_KEY, "0.3.0").unwrap_err();
        assert!(err.contains("signature verification"), "{err}");
        let valid = verify_checksums_text(TEST_SUMS, SIG_SUMS_030, TEST_PUB_KEY, "0.3.0").unwrap();
        assert!(valid.contains_key("raesir-linux-x64.AppImage"));
        assert!(valid.contains_key("raesir-windows-x64-setup.exe"));
    }
}
