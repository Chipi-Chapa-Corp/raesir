use super::detect::managed_dir;
use super::repos::{ProtonRelease, is_safe_build_name};
use sha2::{Digest, Sha256, Sha512};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, PartialEq)]
pub enum InstallProgress {
    Downloading {
        downloaded: u64,
        total: u64,
    },
    Verifying,
    Extracting,
}

impl InstallProgress {
    pub fn percent(&self) -> Option<u8> {
        match self {
            Self::Downloading { downloaded, total } if *total > 0 => {
                Some(((downloaded.saturating_mul(100)) / *total).min(100) as u8)
            }
            _ => None,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Downloading { downloaded, total } if *total > 0 => {
                let pct = (downloaded.saturating_mul(100) / *total).min(100);
                format!("Downloading ({pct}%)…")
            }
            Self::Downloading { .. } => "Downloading…".into(),
            Self::Verifying => "Verifying…".into(),
            Self::Extracting => "Extracting…".into(),
        }
    }
}

pub fn install_release(
    data_dir: &Path,
    release: &ProtonRelease,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(InstallProgress),
) -> Result<PathBuf, String> {
    if !is_safe_build_name(&release.version) {
        return Err(format!("Unsafe Proton build name: {}", release.version));
    }
    let root = managed_dir(data_dir);
    fs::create_dir_all(&root).map_err(|e| format!("Could not create Proton directory: {e}"))?;

    let staging = tempfile::tempdir_in(&root)
        .map_err(|e| format!("Could not create temporary staging directory: {e}"))?;
    let archive_name = release
        .download_url
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("proton.tar.gz");
    let archive_path = staging.path().join(archive_name);

    download_file(
        &release.download_url,
        &archive_path,
        release.size_bytes,
        cancel,
        on_progress,
    )?;

    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }

    if let Some(checksum_url) = &release.checksum_url {
        on_progress(InstallProgress::Verifying);
        if let Ok(text) = crate::http::get_text(checksum_url, &[]) {
            verify_checksum(&archive_path, &text)?;
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }

    on_progress(InstallProgress::Extracting);
    let extract_dir = staging.path().join("extract");
    fs::create_dir_all(&extract_dir).map_err(|e| e.to_string())?;
    extract_tar_safely(&archive_path, &extract_dir)?;

    let extracted_root = unwrap_single_dir(&extract_dir);
    if !extracted_root.join("proton").is_file()
        && !extracted_root.join("bin/wine").is_file()
        && !extracted_root.join("files/bin/wine").is_file()
    {
        return Err("Downloaded archive does not contain a valid Proton or Wine build".into());
    }

    let destination = root.join(&release.version);
    if destination.exists() {
        let backup = staging.path().join("previous");
        fs::rename(&destination, &backup)
            .map_err(|e| format!("Could not replace existing build: {e}"))?;
        if let Err(err) = fs::rename(&extracted_root, &destination) {
            let _ = fs::rename(&backup, &destination);
            return Err(format!("Could not finalize Proton build: {err}"));
        }
    } else {
        fs::rename(&extracted_root, &destination)
            .map_err(|e| format!("Could not finalize Proton build: {e}"))?;
    }

    Ok(destination)
}

pub fn remove_managed_build(data_dir: &Path, version: &str) -> Result<(), String> {
    if !is_safe_build_name(version) {
        return Err(format!("Invalid Proton build name: {version}"));
    }
    let root = managed_dir(data_dir);
    let target = root.join(version);
    if !target.exists() {
        return Err(format!("{version} is not installed"));
    }
    let canonical_root = root.canonicalize().map_err(|e| e.to_string())?;
    let canonical_target = target.canonicalize().map_err(|e| e.to_string())?;
    if !canonical_target.starts_with(&canonical_root) || canonical_target == canonical_root {
        return Err("Refusing to remove a build outside Raesir's managed Proton folder".into());
    }
    fs::remove_dir_all(&canonical_target)
        .map_err(|e| format!("Could not remove {version}: {e}"))
}

fn download_file(
    url: &str,
    destination: &Path,
    expected_size: u64,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(InstallProgress),
) -> Result<(), String> {
    if let Some(local) = url.strip_prefix("file://") {
        let src = Path::new(local);
        let total = fs::metadata(src).map(|m| m.len()).unwrap_or(expected_size);
        fs::copy(src, destination).map_err(|e| format!("Could not copy archive: {e}"))?;
        on_progress(InstallProgress::Downloading {
            downloaded: total,
            total,
        });
        return Ok(());
    }
    let mut response = crate::http::https_only()?
        .get(url)
        .timeout(std::time::Duration::from_secs(3600))
        .send()
        .map_err(|e| format!("Could not download Proton build: {e}"))?
        .error_for_status()
        .map_err(|e| format!("Download failed: {e}"))?;
    let total = response.content_length().unwrap_or(expected_size);
    let mut out = File::create(destination).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64 * 1024];
    let mut downloaded = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let read = response
            .read(&mut buf)
            .map_err(|e| format!("Download interrupted: {e}"))?;
        if read == 0 {
            break;
        }
        out.write_all(&buf[..read]).map_err(|e| e.to_string())?;
        downloaded += read as u64;
        on_progress(InstallProgress::Downloading { downloaded, total });
    }
    out.flush().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn verify_checksum(archive_path: &Path, checksum_text: &str) -> Result<(), String> {
    let expected = checksum_text
        .split_whitespace()
        .next()
        .map(str::trim)
        .filter(|token| token.len() == 64 || token.len() == 128)
        .filter(|token| token.bytes().all(|b| b.is_ascii_hexdigit()));
    let Some(expected) = expected else {
        return Ok(());
    };
    let mut file = File::open(archive_path).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 64 * 1024];
    let actual = if expected.len() == 128 {
        let mut hasher = Sha512::new();
        loop {
            let n = file.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        hex_lower(&hasher.finalize())
    } else {
        let mut hasher = Sha256::new();
        loop {
            let n = file.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        hex_lower(&hasher.finalize())
    };
    if actual.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        Err(format!(
            "Checksum mismatch for {}: expected {expected}, got {actual}",
            archive_path.display()
        ))
    }
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub fn extract_tar_safely(archive: &Path, destination: &Path) -> Result<(), String> {
    let list = Command::new("tar")
        .arg("-tf")
        .arg(archive)
        .output()
        .map_err(|e| format!("Could not inspect archive with tar: {e}"))?;
    if !list.status.success() {
        return Err(format!(
            "Archive verification failed: {}",
            String::from_utf8_lossy(&list.stderr).trim()
        ));
    }
    for entry in String::from_utf8_lossy(&list.stdout).lines() {
        let path = Path::new(entry);
        if path.is_absolute()
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(format!("Unsafe archive entry path: {entry}"));
        }
    }
    let extract = Command::new("tar")
        .arg("-xf")
        .arg(archive)
        .arg("--no-same-owner")
        .arg("-C")
        .arg(destination)
        .output()
        .map_err(|e| format!("Could not extract archive with tar: {e}"))?;
    if !extract.status.success() {
        return Err(format!(
            "Archive extraction failed: {}",
            String::from_utf8_lossy(&extract.stderr).trim()
        ));
    }
    Ok(())
}

fn unwrap_single_dir(extract_dir: &Path) -> PathBuf {
    let entries: Vec<PathBuf> = fs::read_dir(extract_dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    if entries.len() == 1 && entries[0].is_dir() {
        entries[0].clone()
    } else {
        extract_dir.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proton::repos::ProtonSource;

    #[test]
    fn verifies_sha256_and_sha512_checksums() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sample.tar.gz");
        fs::write(&file, b"hello proton").unwrap();
        let sha256 = hex_lower(&Sha256::digest(b"hello proton"));
        let sha512 = hex_lower(&Sha512::digest(b"hello proton"));

        verify_checksum(&file, &format!("{sha256}  sample.tar.gz\n")).unwrap();
        verify_checksum(&file, &format!("{sha512}  sample.tar.gz\n")).unwrap();
        assert!(verify_checksum(&file, &"0".repeat(64)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn installs_and_removes_local_tar_archive_safely() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src/GE-Proton10-4");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("proton"), "#!/bin/sh\necho ok\n").unwrap();

        let archive = dir.path().join("GE-Proton10-4.tar.gz");
        let status = Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(dir.path().join("src"))
            .arg("GE-Proton10-4")
            .status()
            .unwrap();
        assert!(status.success());

        let data_dir = dir.path().join("data");
        let release = ProtonRelease {
            version: "GE-Proton-latest".into(),
            source: ProtonSource::GeProton,
            tag: "GE-Proton10-4".into(),
            date: "2026-10-12".into(),
            download_url: format!("file://{}", archive.display()),
            size_bytes: 0,
            checksum_url: None,
            release_url: String::new(),
            is_latest_channel: true,
        };
        let cancel = AtomicBool::new(false);
        let mut phases = Vec::new();
        let installed =
            install_release(&data_dir, &release, &cancel, &mut |p| phases.push(p)).unwrap();
        assert!(installed.join("proton").is_file());
        assert!(phases.contains(&InstallProgress::Extracting));

        remove_managed_build(&data_dir, "GE-Proton-latest").unwrap();
        assert!(!installed.exists());
        assert!(remove_managed_build(&data_dir, "../escape").is_err());
    }
}
