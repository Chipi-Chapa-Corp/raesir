pub mod detect;
pub mod install;
pub mod prefixes;
pub mod repos;

pub use detect::{InstalledBuild, RunnerKind, RunnerOrigin};
pub use install::InstallProgress;
pub use prefixes::WinePrefixInfo;
pub use repos::{ProtonRelease, ProtonSource};

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const CONFIG_FILE: &str = "proton-manager.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtonConfig {
    #[serde(default)]
    pub default_proton: Option<String>,
    #[serde(default = "default_true")]
    pub auto_update_latest: bool,
    #[serde(default)]
    pub custom_paths: Vec<String>,
    #[serde(default)]
    pub installed_tags: BTreeMap<String, String>,
}

fn default_true() -> bool {
    true
}

impl Default for ProtonConfig {
    fn default() -> Self {
        Self {
            default_proton: None,
            auto_update_latest: true,
            custom_paths: Vec::new(),
            installed_tags: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActiveInstall {
    pub version: String,
    pub progress: InstallProgress,
}

#[derive(Default)]
struct JobsState {
    active: BTreeMap<String, (InstallProgress, Arc<AtomicBool>)>,
    releases_cache: BTreeMap<ProtonSource, Vec<ProtonRelease>>,
}

#[derive(Clone)]
pub struct ProtonManager {
    data_dir: PathBuf,
    config: Arc<Mutex<ProtonConfig>>,
    jobs: Arc<Mutex<JobsState>>,
    include_system: bool,
}

impl ProtonManager {
    pub fn new(data_dir: &Path) -> Self {
        Self::with_system_scan(data_dir, true)
    }

    pub fn with_system_scan(data_dir: &Path, include_system: bool) -> Self {
        let config = load_config(data_dir);
        Self {
            data_dir: data_dir.to_path_buf(),
            config: Arc::new(Mutex::new(config)),
            jobs: Arc::new(Mutex::new(JobsState::default())),
            include_system,
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn config(&self) -> ProtonConfig {
        self.config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn save_config(&self, cfg: &ProtonConfig) -> Result<(), String> {
        crate::storage::write_json(&self.data_dir.join(CONFIG_FILE), cfg)
    }

    pub fn set_auto_update_latest(&self, enabled: bool) -> Result<(), String> {
        let mut cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
        cfg.auto_update_latest = enabled;
        self.save_config(&cfg)
    }

    pub fn set_default_proton(&self, build_name_or_id: Option<String>) -> Result<(), String> {
        let mut cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
        cfg.default_proton = build_name_or_id.filter(|s| !s.trim().is_empty());
        self.save_config(&cfg)
    }

    pub fn add_custom_path(&self, path: String) -> Result<(), String> {
        let trimmed = path.trim().to_owned();
        if trimmed.is_empty() {
            return Ok(());
        }
        let mut cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
        if !cfg.custom_paths.contains(&trimmed) {
            cfg.custom_paths.push(trimmed);
            self.save_config(&cfg)?;
        }
        Ok(())
    }

    pub fn installed_builds(&self) -> Vec<InstalledBuild> {
        let cfg = self.config();
        let mut builds = detect::detect_all(&self.data_dir, &cfg.custom_paths, self.include_system);
        for build in &mut builds {
            if let Some(tag) = cfg.installed_tags.get(&build.name) {
                build.upstream_tag = Some(tag.clone());
            }
        }
        builds
    }

    pub fn resolve_default_build(&self) -> Option<InstalledBuild> {
        let cfg = self.config();
        let builds = self.installed_builds();
        if let Some(wanted) = &cfg.default_proton
            && let Some(found) = builds
                .iter()
                .find(|b| b.name == *wanted || b.id() == *wanted)
        {
            return Some(found.clone());
        }
        builds
            .iter()
            .find(|b| b.kind == RunnerKind::Proton)
            .or_else(|| builds.first())
            .cloned()
    }

    pub fn resolve_build(&self, requested: Option<&str>) -> Option<InstalledBuild> {
        let builds = self.installed_builds();
        if let Some(wanted) = requested.filter(|s| !s.trim().is_empty()) {
            if let Some(found) = builds
                .iter()
                .find(|b| b.name == wanted || b.id() == wanted)
            {
                return Some(found.clone());
            }
        }
        self.resolve_default_build()
    }

    pub fn fetch_releases(
        &self,
        source: ProtonSource,
        force_refresh: bool,
    ) -> Result<Vec<ProtonRelease>, String> {
        if !force_refresh
            && let Some(cached) = self
                .jobs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .releases_cache
                .get(&source)
                .cloned()
        {
            return Ok(cached);
        }
        if std::env::var_os("RAESIR_DISABLE_NETWORK").is_some() {
            return Err("Network requests are disabled".into());
        }
        let json = crate::http::get_text(
            &source.api_url(),
            &[("Accept", "application/vnd.github+json")],
        )?;
        let releases = source.parse_releases(&json)?;
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .releases_cache
            .insert(source, releases.clone());
        Ok(releases)
    }

    pub fn cached_releases(&self, source: ProtonSource) -> Option<Vec<ProtonRelease>> {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .releases_cache
            .get(&source)
            .cloned()
    }

    pub fn active_installs(&self) -> Vec<ActiveInstall> {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
            .iter()
            .map(|(version, (progress, _))| ActiveInstall {
                version: version.clone(),
                progress: progress.clone(),
            })
            .collect()
    }

    pub fn cancel_install(&self, version: &str) {
        if let Some((_, cancel)) = self
            .jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
            .get(version)
        {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    pub fn install_release(&self, release: &ProtonRelease) -> Result<PathBuf, String> {
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            if jobs.active.contains_key(&release.version) {
                return Err(format!("{} is already installing", release.version));
            }
            jobs.active.insert(
                release.version.clone(),
                (
                    InstallProgress::Downloading {
                        downloaded: 0,
                        total: release.size_bytes,
                    },
                    cancel.clone(),
                ),
            );
        }
        let version = release.version.clone();
        let jobs_ref = self.jobs.clone();
        let result = install::install_release(&self.data_dir, release, &cancel, &mut |progress| {
            let mut jobs = jobs_ref.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((slot, _)) = jobs.active.get_mut(&version) {
                *slot = progress;
            }
        });
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active
            .remove(&release.version);
        let path = result?;
        {
            let mut cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
            cfg.installed_tags
                .insert(release.version.clone(), release.tag.clone());
            if cfg.default_proton.is_none() {
                cfg.default_proton = Some(release.version.clone());
            }
            let _ = self.save_config(&cfg);
        }
        Ok(path)
    }

    pub fn remove_build(&self, version: &str) -> Result<(), String> {
        install::remove_managed_build(&self.data_dir, version)?;
        let mut cfg = self.config.lock().unwrap_or_else(|e| e.into_inner());
        cfg.installed_tags.remove(version);
        if cfg.default_proton.as_deref() == Some(version) {
            cfg.default_proton = None;
        }
        self.save_config(&cfg)?;
        Ok(())
    }

    pub fn check_latest_updates_with(
        &self,
        fetch: impl Fn(ProtonSource) -> Result<Vec<ProtonRelease>, String>,
    ) -> Vec<ProtonRelease> {
        let cfg = self.config();
        let builds = self.installed_builds();
        let mut updates = Vec::new();
        for build in builds
            .into_iter()
            .filter(|b| b.origin == RunnerOrigin::Managed && b.is_latest_channel)
        {
            let Some(label) = build.name.strip_suffix("-latest") else {
                continue;
            };
            let Some(source) = ProtonSource::from_label(label) else {
                continue;
            };
            let Ok(releases) = fetch(source) else {
                continue;
            };
            let Some(latest) = releases.into_iter().find(|r| r.is_latest_channel) else {
                continue;
            };
            let installed_tag = cfg.installed_tags.get(&build.name);
            if installed_tag.map(String::as_str) != Some(latest.tag.as_str()) {
                updates.push(latest);
            }
        }
        updates
    }

    pub fn auto_update_latest_with(
        &self,
        fetch: impl Fn(ProtonSource) -> Result<Vec<ProtonRelease>, String>,
    ) -> Result<Vec<String>, String> {
        if !self.config().auto_update_latest {
            return Ok(Vec::new());
        }
        let updates = self.check_latest_updates_with(fetch);
        let mut updated = Vec::new();
        for release in updates {
            self.install_release(&release)?;
            updated.push(format!("{} ({})", release.version, release.tag));
        }
        Ok(updated)
    }

    pub fn auto_update_latest(&self) -> Result<Vec<String>, String> {
        self.auto_update_latest_with(|source| self.fetch_releases(source, true))
    }

    pub fn has_update(&self, release: &ProtonRelease) -> bool {
        if !release.is_latest_channel {
            return false;
        }
        let cfg = self.config();
        let installed = self.installed_builds().iter().any(|b| {
            b.origin == RunnerOrigin::Managed && b.name == release.version
        });
        installed
            && cfg
                .installed_tags
                .get(&release.version)
                .map(String::as_str)
                != Some(release.tag.as_str())
    }
}

fn load_config(data_dir: &Path) -> ProtonConfig {
    std::fs::read_to_string(data_dir.join(CONFIG_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[cfg(unix)]
    fn make_proton_archive(dir: &Path, folder_name: &str, marker: &str) -> PathBuf {
        let src = dir.join("stage").join(folder_name);
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("proton"), format!("#!/bin/sh\n# {marker}\n")).unwrap();
        let archive = dir.join(format!("{folder_name}.tar.gz"));
        let status = Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(dir.join("stage"))
            .arg(folder_name)
            .status()
            .unwrap();
        assert!(status.success());
        archive
    }

    #[cfg(unix)]
    #[test]
    fn manages_default_proton_and_auto_updates_latest_channel() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let manager = ProtonManager::with_system_scan(&data, false);
        assert!(manager.config().auto_update_latest);

        let v1_archive = make_proton_archive(dir.path(), "GE-Proton10-1", "v1");
        let v1 = ProtonRelease {
            version: "GE-Proton-latest".into(),
            source: ProtonSource::GeProton,
            tag: "GE-Proton10-1".into(),
            date: "2026-09-01".into(),
            download_url: format!("file://{}", v1_archive.display()),
            size_bytes: 0,
            checksum_url: None,
            release_url: String::new(),
            is_latest_channel: true,
        };
        manager.install_release(&v1).unwrap();
        assert_eq!(
            manager.resolve_default_build().unwrap().name,
            "GE-Proton-latest"
        );
        assert_eq!(
            manager.config().installed_tags.get("GE-Proton-latest").map(String::as_str),
            Some("GE-Proton10-1")
        );

        let v2_archive = make_proton_archive(dir.path(), "GE-Proton10-2", "v2");
        let v2 = ProtonRelease {
            tag: "GE-Proton10-2".into(),
            download_url: format!("file://{}", v2_archive.display()),
            ..v1.clone()
        };
        assert!(manager.has_update(&v2));
        let updated = manager
            .auto_update_latest_with(|_| Ok(vec![v2.clone()]))
            .unwrap();
        assert_eq!(updated, vec!["GE-Proton-latest (GE-Proton10-2)"]);
        assert!(!manager.has_update(&v2));
        let proton_script =
            std::fs::read_to_string(detect::managed_dir(&data).join("GE-Proton-latest/proton"))
                .unwrap();
        assert!(proton_script.contains("v2"));

        manager.set_auto_update_latest(false).unwrap();
        let v3 = ProtonRelease {
            tag: "GE-Proton10-3".into(),
            ..v2.clone()
        };
        assert!(
            manager
                .auto_update_latest_with(|_| Ok(vec![v3.clone()]))
                .unwrap()
                .is_empty()
        );

        manager.remove_build("GE-Proton-latest").unwrap();
        assert!(manager.installed_builds().is_empty());
    }
}
