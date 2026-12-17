pub mod gamemode;
pub mod gpu;
pub mod lsfg;
pub mod reshade;
pub mod sandbox;
pub mod umu;

use crate::{
    diagnostics::{self, DiagnosticInput, DiagnosticReport, RunKind},
    mangohud::{MangoHudGameOverride, MangoHudStore},
    model::{ActionTarget, LibraryGame, Os},
    proton::{ProtonManager, RunnerKind, prefixes},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

const TUNING_FILE: &str = "launch-tuning.json";
const DEFAULTS_FILE: &str = "launch-defaults.json";

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalLaunchDefaults {
    #[serde(default = "default_true")]
    pub gamemode: bool,
    #[serde(default = "default_true")]
    pub anti_lag: bool,
    #[serde(default)]
    pub wayland: bool,
    #[serde(default)]
    pub low_latency: bool,
    #[serde(default)]
    pub gamemode_auto_install_dismissed: bool,
}

impl Default for GlobalLaunchDefaults {
    fn default() -> Self {
        Self {
            gamemode: true,
            anti_lag: true,
            wayland: false,
            low_latency: false,
            gamemode_auto_install_dismissed: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompanionProgram {
    pub path: String,
    #[serde(default)]
    pub args: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GameTuning {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wine_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub umu_game_id: Option<String>,
    #[serde(default)]
    pub gamescope: bool,
    #[serde(default)]
    pub gamescope_args: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamemode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wayland: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub low_latency: Option<bool>,
    #[serde(default)]
    pub sandbox: sandbox::SandboxConfig,
    #[serde(default)]
    pub reshade: reshade::ReShadeConfig,
    #[serde(default)]
    pub lsfg: lsfg::LsfgConfig,
    #[serde(default)]
    pub mangohud: MangoHudGameOverride,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps_limit: Option<u32>,
    #[serde(default)]
    pub gpu: gpu::GpuTuning,
    #[serde(default)]
    pub launch_args: String,
    #[serde(default)]
    pub env_vars: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_launch_script: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_launch_script: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub companions: Vec<CompanionProgram>,
}

impl GameTuning {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone)]
pub struct TuningStore {
    data_dir: PathBuf,
    map: Arc<Mutex<BTreeMap<String, GameTuning>>>,
    defaults: Arc<Mutex<GlobalLaunchDefaults>>,
}

impl TuningStore {
    pub fn new(data_dir: &Path) -> Self {
        let map = std::fs::read_to_string(data_dir.join(TUNING_FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let defaults = std::fs::read_to_string(data_dir.join(DEFAULTS_FILE))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Self {
            data_dir: data_dir.to_path_buf(),
            map: Arc::new(Mutex::new(map)),
            defaults: Arc::new(Mutex::new(defaults)),
        }
    }

    pub fn defaults(&self) -> GlobalLaunchDefaults {
        self.defaults
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_defaults(&self, next: GlobalLaunchDefaults) -> Result<(), String> {
        {
            let mut slot = self.defaults.lock().unwrap_or_else(|e| e.into_inner());
            *slot = next.clone();
        }
        crate::storage::write_json(&self.data_dir.join(DEFAULTS_FILE), &next)
    }

    pub fn update_defaults(
        &self,
        mutate: impl FnOnce(&mut GlobalLaunchDefaults),
    ) -> Result<GlobalLaunchDefaults, String> {
        let mut current = self.defaults();
        mutate(&mut current);
        self.set_defaults(current.clone())?;
        Ok(current)
    }

    pub fn get(&self, game_key: &str) -> GameTuning {
        self.map
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(game_key)
            .cloned()
            .unwrap_or_default()
    }

    pub fn set(&self, game_key: &str, tuning: GameTuning) -> Result<(), String> {
        let snapshot = {
            let mut map = self.map.lock().unwrap_or_else(|e| e.into_inner());
            if tuning.is_default() {
                map.remove(game_key);
            } else {
                map.insert(game_key.to_owned(), tuning);
            }
            map.clone()
        };
        crate::storage::write_json(&self.data_dir.join(TUNING_FILE), &snapshot)
    }

    pub fn update(
        &self,
        game_key: &str,
        mutate: impl FnOnce(&mut GameTuning),
    ) -> Result<GameTuning, String> {
        let mut current = self.get(game_key);
        mutate(&mut current);
        self.set(game_key, current.clone())?;
        Ok(current)
    }
}

pub fn parse_env_text(text: &str) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            if !key.is_empty() {
                env.insert(key.to_owned(), value.trim().to_owned());
            }
        }
    }
    env
}

pub fn format_env_text(env: &BTreeMap<String, String>) -> String {
    env.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn parse_launch_args(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    shlex::split(trimmed)
        .unwrap_or_else(|| trimmed.split_whitespace().map(str::to_owned).collect())
}

pub fn local_install_dir(game: &LibraryGame) -> Option<PathBuf> {
    game.installations
        .iter()
        .find(|i| i.os == Os::host() && matches!(i.state.as_str(), "installed" | "external") && !i.path.is_empty())
        .map(|i| PathBuf::from(&i.path))
}

pub fn detect_game_executable(game: &LibraryGame) -> Option<PathBuf> {
    if let Some(action) = &game.launch
        && let ActionTarget::Command { program, args, .. } = &action.target
    {
        for candidate in std::iter::once(program).chain(args.iter()) {
            let p = Path::new(candidate);
            if p.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                && p.is_file()
            {
                return Some(p.to_path_buf());
            }
        }
    }
    let dir = local_install_dir(game)?;
    let mut candidates = Vec::new();
    collect_top_exes(&dir, 0, &mut candidates);
    candidates.sort_by_key(|p| {
        let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let deprioritized = name.contains("unins")
            || name.contains("crash")
            || name.contains("redist")
            || name.contains("dxsetup")
            || name.contains("vcredist")
            || name.contains("unitycrashhandler");
        (deprioritized, std::cmp::Reverse(size))
    });
    candidates.into_iter().next()
}

fn collect_top_exes(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 2 || out.len() >= 32 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        {
            out.push(path);
        } else if path.is_dir() && depth < 2 {
            collect_top_exes(&path, depth + 1, out);
        }
    }
}

pub fn launch_log_path(cache_dir: &Path, game_key: &str) -> PathBuf {
    cache_dir
        .join("launch-logs")
        .join(format!("{}.log", prefixes::sanitize_key(game_key)))
}

#[derive(Clone, Debug)]
pub struct PreparedCommand {
    pub target: ActionTarget,
    pub run_kind: RunKind,
    pub prefix: Option<PathBuf>,
    pub exe: Option<PathBuf>,
    pub log_path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct ToolAvailability {
    pub gamescope: Option<String>,
    pub gamemoderun: Option<String>,
    pub gamemode_state: gamemode::GameModeInstallState,
    pub mesa_anti_lag: bool,
    pub mangohud: Option<String>,
    pub bwrap: Option<sandbox::BwrapInfo>,
    pub lsfg: lsfg::LsfgInstall,
    pub gpus: Vec<gpu::DetectedGpu>,
}

impl ToolAvailability {
    pub fn probe() -> Self {
        Self::probe_with_data(None)
    }

    pub fn probe_with_data(data_dir: Option<&Path>) -> Self {
        let mangohud = data_dir
            .and_then(crate::mangohud::managed_binary)
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| crate::discovery::program("mangohud"));
        let gamemode_state = data_dir
            .map(gamemode::detect_state)
            .unwrap_or_else(|| {
                if gamemode::daemon_available() && gamemode::runner_binary().is_some() {
                    gamemode::GameModeInstallState::System
                } else {
                    gamemode::GameModeInstallState::NotInstalled
                }
            });
        Self {
            gamescope: crate::discovery::program("gamescope"),
            gamemoderun: gamemode::runner_binary(),
            gamemode_state,
            mesa_anti_lag: gpu::detect_mesa_anti_lag(),
            mangohud,
            bwrap: sandbox::detect_bwrap(),
            lsfg: lsfg::detect_install(),
            gpus: gpu::detect_gpus(),
        }
    }
}

pub fn apply_tuning(
    base: &ActionTarget,
    game: &LibraryGame,
    tuning: &GameTuning,
    defaults: &GlobalLaunchDefaults,
    data_dir: &Path,
    cache_dir: &Path,
    proton: &ProtonManager,
    mangohud: &MangoHudStore,
    tools: &ToolAvailability,
) -> Result<PreparedCommand, String> {
    let ActionTarget::Command {
        mut program,
        mut args,
        mut env,
        cwd,
    } = base.clone()
    else {
        return Err("Launch tuning can only wrap command targets".into());
    };

    let exe = detect_game_executable(game);
    let install_dir = local_install_dir(game);
    let mut run_kind = detect_run_kind(&program, &args, &env);

    // 1. Runner & prefix overrides (Linux)
    let mut active_prefix: Option<PathBuf> = command_prefix(base);

    if cfg!(target_os = "linux") {
        let selected_build = tuning
            .runner
            .as_deref()
            .and_then(|r| proton.resolve_build(Some(r)));
        if let Some(custom_prefix) = tuning
            .wine_prefix
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty())
        {
            let pfx = PathBuf::from(custom_prefix);
            active_prefix = Some(pfx.clone());
            env.insert("WINEPREFIX".into(), pfx.to_string_lossy().into_owned());
            if env.contains_key("STEAM_COMPAT_DATA_PATH")
                || flatpak_steam_app_index(&program, &args).is_some()
                || selected_build
                    .as_ref()
                    .is_some_and(|b| b.kind == RunnerKind::Proton)
            {
                let compat = prefixes::compat_data_dir(&pfx);
                env.insert(
                    "STEAM_COMPAT_DATA_PATH".into(),
                    compat.to_string_lossy().into_owned(),
                );
                if !compat.join("pfx").is_dir() {
                    ensure_flatpak_steam_initializes_prefix(&program, &mut args);
                }
            }
        }

        if let Some(build) = selected_build {
            let prefix = active_prefix
                .clone()
                .unwrap_or_else(|| prefixes::default_prefix_for_game(data_dir, &game.key));
            active_prefix = Some(prefix.clone());
            run_kind = match build.kind {
                RunnerKind::Proton => RunKind::Proton,
                RunnerKind::Wine => RunKind::Wine,
            };
            if build.kind == RunnerKind::Proton
                && swap_flatpak_steam_proton(&program, &mut args, &build)
            {
            } else if let Some(target_exe) = &exe {
                let rebuilt = prefixes::build_prefix_exe_command(&build, &prefix, target_exe, &[], None);
                if let ActionTarget::Command {
                    program: new_prog,
                    args: new_args,
                    env: new_env,
                    ..
                } = rebuilt
                {
                    program = new_prog;
                    args = new_args;
                    for (k, v) in new_env {
                        env.insert(k, v);
                    }
                }
            } else if build.kind == RunnerKind::Proton {
                env.insert(
                    "PROTONPATH".into(),
                    build.root.to_string_lossy().into_owned(),
                );
            }
        }

        // 2. umu GAMEID auto-resolution
        if run_kind == RunKind::Proton
            && (Path::new(&program)
                .file_name()
                .is_some_and(|n| n == "umu-run")
                || env.contains_key("GAMEID")
                || tuning.umu_game_id.as_deref().is_some_and(|s| !s.trim().is_empty()))
        {
            let umu_db = umu::load_cached(cache_dir);
            if let Some(resolved) = umu::resolve(
                &umu_db,
                &game.store,
                &game.id,
                &game.title,
                tuning.umu_game_id.as_deref(),
            ) {
                env.insert("GAMEID".into(), resolved.id);
            }
        }
    }

    // 3. Append custom launch arguments
    let extra_args = parse_launch_args(&tuning.launch_args);
    args.extend(extra_args);

    // 4. GPU flags, Native Wayland & Low-latency queue (Linux)
    if cfg!(target_os = "linux") {
        let gpu_env = gpu::linux_env(
            &tuning.gpu,
            &tools.gpus,
            run_kind == RunKind::Proton,
            defaults.anti_lag,
            tools.mesa_anti_lag,
        );
        env.extend(gpu_env);

        if run_kind == RunKind::Proton && tuning.wayland.unwrap_or(defaults.wayland) {
            env.insert("PROTON_ENABLE_WAYLAND".into(), "1".into());
        }
        if run_kind.is_windows() && tuning.low_latency.unwrap_or(defaults.low_latency) {
            let merged = merge_dxvk_config(
                env.get("DXVK_CONFIG").map(String::as_str),
                "dxgi.maxFrameLatency = 1",
            );
            env.insert("DXVK_CONFIG".into(), merged);
        }
    }

    // 5. Lossless Scaling (lsfg-vk)
    if tuning.lsfg.enabled {
        let Some(layer) = tools.lsfg.layer else {
            return Err("Lossless Scaling is enabled, but lsfg-vk is not installed.".into());
        };
        if tools.lsfg.dll_path.is_none() && tuning.lsfg.profile.trim().is_empty() {
            return Err(
                "Lossless Scaling is enabled, but Lossless Scaling DLL was not found in Steam."
                    .into(),
            );
        }
        env.extend(lsfg::env_for_layer(
            &tuning.lsfg,
            layer,
            tools.lsfg.dll_path.as_deref(),
        ));
    }

    // 6. ReShade anti-cheat guard & WINEDLLOVERRIDES
    if tuning.reshade.enabled {
        let ac_db = diagnostics::anticheat::load_cached(cache_dir);
        let inspection = reshade::inspect_game(
            exe.as_deref(),
            install_dir.as_deref(),
            &game.store,
            &game.id,
            &game.title,
            &ac_db,
            &tuning.reshade,
        );
        if let Some(override_str) = reshade::dll_override_for_launch(&tuning.reshade, &inspection)?
        {
            let merged =
                reshade::merge_winedlloverrides(env.get("WINEDLLOVERRIDES").map(String::as_str), &override_str);
            env.insert("WINEDLLOVERRIDES".into(), merged);
        }
    }

    // 7. MangoHud managed config + FPS limit
    let is_flatpak_steam = flatpak_steam_app_index(&program, &args).is_some();
    let effective_mangohud = mangohud.resolve_game_config(&tuning.mangohud, tuning.fps_limit);
    let mut mangohud_conf = None;
    if let Some(mh_cfg) = effective_mangohud {
        if is_flatpak_steam {
            env.insert("MANGOHUD".into(), "1".into());
            env.insert("MANGOHUD_CONFIG".into(), mh_cfg.render_inline_env());
        } else {
            let conf_path = mangohud.write_game_conf(&game.key, &tuning.mangohud, tuning.fps_limit)?;
            if let Some(conf_path) = conf_path {
                env.insert(
                    "MANGOHUD_CONFIGFILE".into(),
                    conf_path.to_string_lossy().into_owned(),
                );
                env.insert("MANGOHUD".into(), "1".into());
                if let Some(layer_dir) = crate::mangohud::managed_layer_dir(data_dir) {
                    let layer_str = layer_dir.to_string_lossy().into_owned();
                    let merged = match env.get("VK_ADD_LAYER_PATH") {
                        Some(existing) if !existing.is_empty() => format!("{layer_str}:{existing}"),
                        _ => layer_str,
                    };
                    env.insert("VK_ADD_LAYER_PATH".into(), merged);
                }
                mangohud_conf = Some(conf_path);
            }
        }
    } else if let Some(limit) = tuning.fps_limit.filter(|&v| v > 0) {
        env.insert("DXVK_FRAME_RATE".into(), limit.to_string());
        env.insert("VKD3D_FRAME_RATE".into(), limit.to_string());
    }

    // 8. Diagnostic Wine module logging (so fast exits catch missing DLLs automatically)
    if run_kind.is_windows() && !env.contains_key("WINEDEBUG") && !tuning.env_vars.contains_key("WINEDEBUG") {
        env.insert(
            "WINEDEBUG".into(),
            diagnostics::WINEDEBUG_DIAGNOSTIC.into(),
        );
    }

    // 9. User custom env vars (always win over generated env vars)
    for (k, v) in &tuning.env_vars {
        if k == "DXVK_CONFIG"
            && let Some(existing) = env.get("DXVK_CONFIG")
        {
            env.insert(k.clone(), merge_dxvk_config(Some(existing), v));
        } else {
            env.insert(k.clone(), v.clone());
        }
    }

    if cfg!(target_os = "linux") {
        forward_env_into_flatpak_steam(&program, &mut args, &env, data_dir);
    }

    // 10. Wrappers in proper nesting order (innermost first): bwrap -> mangohud -> gamemoderun -> gamescope
    if tuning.sandbox.enabled {
        let Some(bwrap) = &tools.bwrap else {
            return Err(sandbox::unavailable_reason()
                .unwrap_or_else(|| "Bubblewrap (bwrap) is unavailable.".into()));
        };
        if !bwrap.supported() {
            return Err(format!(
                "bubblewrap {}.{}.{} is too old (0.5.0+ required).",
                bwrap.version.0, bwrap.version.1, bwrap.version.2
            ));
        }
        let host_home = crate::platform::home().unwrap_or_else(|| PathBuf::from("/tmp"));
        let owner_key = active_prefix
            .as_ref()
            .map(|p| format!("prefix:{}", p.to_string_lossy()))
            .unwrap_or_else(|| format!("game:{}", game.key));
        let private_home = sandbox::private_home_dir(data_dir, &owner_key);
        let mut binds = Vec::new();
        let mut make_dirs = vec![private_home.clone()];
        if let Some(dir) = &install_dir {
            binds.push(sandbox::SandboxBind {
                path: dir.clone(),
                writable: tuning.sandbox.game_folder,
                required: false,
            });
        }
        if let Some(pfx) = &active_prefix {
            let compat = prefixes::compat_data_dir(pfx);
            make_dirs.push(compat.clone());
            binds.push(sandbox::SandboxBind {
                path: compat,
                writable: true,
                required: true,
            });
        }
        if let Some(conf_path) = &mangohud_conf {
            binds.push(sandbox::SandboxBind {
                path: conf_path.clone(),
                writable: false,
                required: false,
            });
        }
        let plan = sandbox::SandboxPlan {
            bwrap_path: bwrap.path.clone(),
            host_home,
            private_home,
            binds,
            make_dirs,
        };
        let mut wrapped = sandbox::build_wrapper_args(&tuning.sandbox, &plan);
        wrapped.push(program);
        wrapped.extend(args);
        program = wrapped.remove(0);
        args = wrapped;
    }

    if mangohud_conf.is_some()
        && let Some(mh) = &tools.mangohud
    {
        let mut wrapped = vec![program];
        wrapped.extend(args);
        program = mh.clone();
        args = wrapped;
    }

    let want_gamemode = tuning.gamemode.unwrap_or(defaults.gamemode);
    if want_gamemode {
        if let Some(gm) = &tools.gamemoderun
            && tools.gamemode_state.available()
        {
            let mut wrapped = vec![program];
            wrapped.extend(args);
            program = gm.clone();
            args = wrapped;
        } else if tuning.gamemode == Some(true) {
            return Err("GameMode is enabled, but gamemoderun is not installed.".into());
        }
    }

    if tuning.gamescope {
        if let Some(gs) = &tools.gamescope {
            let mut gs_args = parse_launch_args(&tuning.gamescope_args);
            if let Some(limit) = tuning.fps_limit.filter(|&v| v > 0)
                && !gs_args.iter().any(|a| a == "-r" || a == "--nested-refresh")
            {
                gs_args.extend(["-r".into(), limit.to_string()]);
            }
            gs_args.push("--".into());
            gs_args.push(program);
            gs_args.extend(args);
            program = gs.clone();
            args = gs_args;
        } else {
            return Err("Gamescope is enabled, but gamescope is not installed.".into());
        }
    }

    Ok(PreparedCommand {
        target: ActionTarget::Command {
            program,
            args,
            env,
            cwd,
        },
        run_kind,
        prefix: active_prefix,
        exe,
        log_path: launch_log_path(cache_dir, &game.key),
    })
}

fn merge_dxvk_config(existing: Option<&str>, addition: &str) -> String {
    let mut entries: Vec<String> = Vec::new();
    for raw in existing.into_iter().chain(std::iter::once(addition)) {
        for part in raw.split(';') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((key, _)) = trimmed.split_once('=') {
                let key = key.trim();
                entries.retain(|e| {
                    e.split_once('=')
                        .map(|(k, _)| k.trim() != key)
                        .unwrap_or(true)
                });
            }
            entries.push(trimmed.to_owned());
        }
    }
    entries.join("; ")
}

fn flatpak_steam_app_index(program: &str, args: &[String]) -> Option<usize> {
    if !Path::new(program).file_name().is_some_and(|n| n == "flatpak")
        || args.first().map(String::as_str) != Some("run")
    {
        return None;
    }
    let sep = args.iter().position(|a| a == "--").unwrap_or(args.len());
    args[1..sep]
        .iter()
        .rposition(|a| !a.starts_with('-'))
        .map(|i| i + 1)
        .filter(|&i| args[i] == "com.valvesoftware.Steam")
}

pub fn command_prefix(target: &ActionTarget) -> Option<PathBuf> {
    let ActionTarget::Command {
        program, args, env, ..
    } = target
    else {
        return None;
    };
    env.get("WINEPREFIX")
        .or_else(|| env.get("STEAM_COMPAT_DATA_PATH"))
        .map(PathBuf::from)
        .or_else(|| {
            flatpak_steam_env_value(program, args, "STEAM_COMPAT_DATA_PATH")
                .or_else(|| flatpak_steam_env_value(program, args, "WINEPREFIX"))
                .map(PathBuf::from)
        })
}

fn flatpak_steam_env_value<'a>(program: &str, args: &'a [String], key: &str) -> Option<&'a str> {
    let app_idx = flatpak_steam_app_index(program, args)?;
    let prefix = format!("--env={key}=");
    args[1..app_idx]
        .iter()
        .rev()
        .find_map(|arg| arg.strip_prefix(&prefix))
}

fn swap_flatpak_steam_proton(
    program: &str,
    args: &mut [String],
    build: &crate::proton::InstalledBuild,
) -> bool {
    let Some(app_idx) = flatpak_steam_app_index(program, args) else {
        return false;
    };
    let Some(sep) = args[app_idx..].iter().position(|a| a == "--").map(|i| app_idx + i) else {
        return false;
    };
    let Some(proton_arg) = args.get_mut(sep + 1) else {
        return false;
    };
    if !Path::new(proton_arg.as_str())
        .file_name()
        .is_some_and(|n| n == "proton")
    {
        return false;
    }
    *proton_arg = build.bin.to_string_lossy().into_owned();
    if let Some(root_str) = flatpak_steam_env_value(program, args, "STEAM_COMPAT_CLIENT_INSTALL_PATH")
        .map(str::to_owned)
        && let Ok(manifest) = crate::steam::read_text(&build.root.join("toolmanifest.vdf"))
        && let Ok(parsed) = crate::vdf::parse(&manifest)
        && let Some(runtime_id) = parsed
            .get("manifest")
            .and_then(|m| m.field("require_tool_appid"))
            .and_then(|s| s.parse::<u32>().ok())
        && let Some(runtime_dir) =
            crate::steam_control::installed_app_dir(Path::new(&root_str), runtime_id)
    {
        let runtime = runtime_dir.join("run");
        if runtime.is_file()
            && let Some(cmd_arg) = args[1..app_idx]
                .iter_mut()
                .find(|a| a.starts_with("--command="))
        {
            *cmd_arg = format!("--command={}", runtime.to_string_lossy());
        }
    }
    true
}

fn ensure_flatpak_steam_initializes_prefix(program: &str, args: &mut [String]) {
    let Some(app_idx) = flatpak_steam_app_index(program, args) else {
        return;
    };
    let Some(sep) = args[app_idx..].iter().position(|a| a == "--").map(|i| app_idx + i) else {
        return;
    };
    if let Some(verb) = args.get_mut(sep + 2)
        && verb == "runinprefix"
    {
        *verb = "waitforexitandrun".into();
    }
}

fn forward_env_into_flatpak_steam(
    program: &str,
    args: &mut Vec<String>,
    env: &BTreeMap<String, String>,
    data_dir: &Path,
) {
    let Some(mut app_idx) = flatpak_steam_app_index(program, args) else {
        return;
    };
    let private_root = data_dir.to_string_lossy();
    for (key, value) in env {
        if !private_root.is_empty() && value.contains(private_root.as_ref()) {
            continue;
        }
        let flag = format!("--env={key}={value}");
        let prefix = format!("--env={key}=");
        if let Some(existing) = args[1..app_idx]
            .iter_mut()
            .find(|a| a.starts_with(&prefix))
        {
            *existing = flag;
        } else {
            args.insert(app_idx, flag);
            app_idx += 1;
        }
    }
}

fn detect_run_kind(program: &str, args: &[String], env: &BTreeMap<String, String>) -> RunKind {
    if env.contains_key("PROTONPATH")
        || env.contains_key("STEAM_COMPAT_DATA_PATH")
        || Path::new(program)
            .file_name()
            .is_some_and(|n| n == "umu-run" || n == "proton")
        || args.iter().any(|a| a.ends_with("/proton") || a == "runinprefix")
    {
        RunKind::Proton
    } else if env.contains_key("WINEPREFIX")
        || Path::new(program)
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("wine"))
    {
        RunKind::Wine
    } else {
        RunKind::Native
    }
}

pub fn run_script(script_path: &str, env: &BTreeMap<String, String>) -> Result<(), String> {
    let trimmed = script_path.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    let path = Path::new(trimmed);
    if !path.is_file() {
        return Err(format!("Launch script not found: {trimmed}"));
    }
    #[cfg(unix)]
    let output = Command::new("/bin/sh")
        .arg(path)
        .envs(env)
        .output()
        .map_err(|e| format!("Could not run script {trimmed}: {e}"))?;
    #[cfg(windows)]
    let output = Command::new("cmd")
        .args(["/C", trimmed])
        .envs(env)
        .output()
        .map_err(|e| format!("Could not run script {trimmed}: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        Err(if stderr.is_empty() {
            format!("Script {trimmed} exited with {}", output.status)
        } else {
            format!("Script {trimmed} failed: {stderr}")
        })
    }
}

pub fn spawn_companions(
    companions: &[CompanionProgram],
    env: &BTreeMap<String, String>,
) -> Vec<Child> {
    let mut children = Vec::new();
    for comp in companions {
        let path = comp.path.trim();
        if path.is_empty() {
            continue;
        }
        let mut cmd = Command::new(path);
        cmd.args(parse_launch_args(&comp.args))
            .envs(env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Ok(child) = cmd.spawn() {
            children.push(child);
        }
    }
    children
}

pub fn build_diagnostic_report(
    game: &LibraryGame,
    tuning: &GameTuning,
    run_kind: RunKind,
    prefix: Option<&Path>,
    exe: Option<&Path>,
    exit_code: Option<i32>,
    elapsed_ms: u64,
    log: String,
    log_path: Option<PathBuf>,
    cache_dir: &Path,
) -> DiagnosticReport {
    let pe_imports = exe
        .and_then(|p| diagnostics::pe::imports(p).ok())
        .unwrap_or_default();
    let installed_winetricks = prefix
        .map(diagnostics::read_installed_winetricks)
        .unwrap_or_default();
    let has_dxvk = prefix.map(diagnostics::prefix_has_dxvk).unwrap_or(true);
    let has_vkd3d = prefix.map(diagnostics::prefix_has_vkd3d).unwrap_or(true);
    let ac_db = diagnostics::anticheat::load_cached(cache_dir);
    let anticheat = diagnostics::anticheat::lookup(
        &ac_db,
        &game.store,
        &game.id,
        &game.title,
        local_install_dir(game).as_deref(),
    );

    let input = DiagnosticInput {
        game_key: game.key.clone(),
        game_title: game.title.clone(),
        run_kind,
        exit_code,
        elapsed_ms,
        log,
        log_path,
        pe_imports,
        installed_winetricks,
        prefix_has_dxvk: has_dxvk,
        prefix_has_vkd3d: has_vkd3d,
        anticheat,
        max_map_count: diagnostics::read_max_map_count(),
        sandbox_enabled: tuning.sandbox.enabled,
        reshade_enabled: tuning.reshade.enabled,
    };
    diagnostics::diagnose(&input)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mangohud::{MangoHudGameMode, MangoHudPreset};
    use crate::model::Installation;

    fn sample_game(dir: &Path) -> LibraryGame {
        let exe = dir.join("game.exe");
        std::fs::write(
            &exe,
            diagnostics::pe::build_test_pe(diagnostics::pe::MACHINE_X64, &["dxgi.dll"], &[]),
        )
        .unwrap();
        let mut game = crate::catalog::entry("epic", "Calluna", "Control", vec![], "fixture");
        game.installations.push(Installation {
            library: dir.to_string_lossy().into_owned(),
            path: dir.to_string_lossy().into_owned(),
            os: Os::host(),
            state: "installed".into(),
            last_seen: 0,
        });
        game
    }

    #[test]
    fn tuning_store_round_trips_and_drops_default_entries() {
        let dir = tempfile::tempdir().unwrap();
        let store = TuningStore::new(dir.path());
        assert!(store.get("steam:1").is_default());

        let mut tuning = GameTuning::default();
        tuning.gamemode = Some(true);
        tuning.wayland = Some(true);
        tuning.low_latency = Some(true);
        tuning.fps_limit = Some(120);
        tuning.env_vars = parse_env_text("FOO=bar\n# comment\nBAZ=1=2");
        store.set("steam:1", tuning.clone()).unwrap();

        let reopened = TuningStore::new(dir.path());
        let loaded = reopened.get("steam:1");
        assert_eq!(loaded.gamemode, Some(true));
        assert_eq!(loaded.wayland, Some(true));
        assert_eq!(loaded.low_latency, Some(true));
        assert_eq!(loaded.fps_limit, Some(120));
        assert_eq!(loaded.env_vars.get("FOO").map(String::as_str), Some("bar"));
        assert_eq!(loaded.env_vars.get("BAZ").map(String::as_str), Some("1=2"));

        reopened.set("steam:1", GameTuning::default()).unwrap();
        assert!(TuningStore::new(dir.path()).get("steam:1").is_default());

        let defaults = reopened.defaults();
        assert!(defaults.gamemode);
        assert!(defaults.anti_lag);
        assert!(!defaults.wayland);
        assert!(!defaults.low_latency);
        reopened
            .update_defaults(|d| {
                d.gamemode = false;
                d.wayland = true;
            })
            .unwrap();
        let reloaded_defaults = TuningStore::new(dir.path()).defaults();
        assert!(!reloaded_defaults.gamemode);
        assert!(reloaded_defaults.wayland);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn apply_tuning_wraps_in_correct_order_and_sets_mangohud_umu_gpu_lsfg_reshade_and_winedebug() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let cache = dir.path().join("cache");
        let game_dir = dir.path().join("game");
        std::fs::create_dir_all(&game_dir).unwrap();
        let game = sample_game(&game_dir);

        // Seed cached umu database
        crate::storage::write_json(
            &cache.join("umu_database.json"),
            &vec![umu::UmuEntry {
                title: "Control".into(),
                umu_id: "umu-870780".into(),
                codename: Some("Calluna".into()),
                store: Some("egs".into()),
            }],
        )
        .unwrap();

        let proton_mgr = ProtonManager::with_system_scan(&data, false);
        let mangohud_store = MangoHudStore::new(&data);

        let base = ActionTarget::Command {
            program: "/usr/bin/umu-run".into(),
            args: vec![game_dir.join("game.exe").to_string_lossy().into_owned()],
            env: BTreeMap::from([
                ("PROTONPATH".into(), "/proton/GE".into()),
                ("WINEPREFIX".into(), "/prefixes/control".into()),
            ]),
            cwd: Some(game_dir.to_string_lossy().into_owned()),
        };

        let mut tuning = GameTuning::default();
        tuning.gamescope = true;
        tuning.gamescope_args = "-W 1920 -H 1080".into();
        tuning.gamemode = Some(true);
        tuning.sandbox.enabled = true;
        tuning.reshade.enabled = true;
        tuning.lsfg.enabled = true;
        tuning.lsfg.multiplier = 2;
        tuning.mangohud.mode = MangoHudGameMode::Enabled;
        tuning.mangohud.preset = Some(MangoHudPreset::Raesir);
        tuning.fps_limit = Some(144);
        tuning.gpu.dlss_upgrade = true;
        tuning.gpu.smooth_motion = true;
        tuning.launch_args = "--skip-intro".into();
        tuning.env_vars.insert("CUSTOM_FLAG".into(), "yes".into());

        let tools = ToolAvailability {
            gamescope: Some("/usr/bin/gamescope".into()),
            gamemoderun: Some("/usr/bin/gamemoderun".into()),
            gamemode_state: gamemode::GameModeInstallState::System,
            mesa_anti_lag: false,
            mangohud: Some("/usr/bin/mangohud".into()),
            bwrap: Some(sandbox::BwrapInfo {
                path: "/usr/bin/bwrap".into(),
                version: (0, 11, 0),
            }),
            lsfg: lsfg::LsfgInstall {
                layer: Some(lsfg::LsfgLayer::V2),
                dll_path: Some(PathBuf::from("/steam/lsfg-vk.dll")),
                profiles: vec![],
            },
            gpus: vec![gpu::DetectedGpu {
                pci_slot: "0000:01:00.0".into(),
                vendor_id: gpu::PCI_NVIDIA,
                device_id: 0x2684,
                vendor: gpu::GpuVendor::Nvidia,
                name: "NVIDIA".into(),
                primary: true,
            }],
        };

        let prepared = apply_tuning(
            &base,
            &game,
            &tuning,
            &GlobalLaunchDefaults::default(),
            &data,
            &cache,
            &proton_mgr,
            &mangohud_store,
            &tools,
        )
        .unwrap();

        let ActionTarget::Command { program, args, env, .. } = prepared.target else {
            panic!("expected command");
        };
        assert_eq!(program, "/usr/bin/gamescope");
        // Verify nesting order: gamescope ... -- gamemoderun mangohud /bin/sh -c <bwrap> raesir-sandbox /usr/bin/umu-run ... --skip-intro
        let sep = args.iter().position(|a| a == "--").unwrap();
        assert_eq!(args[sep + 1], "/usr/bin/gamemoderun");
        assert_eq!(args[sep + 2], "/usr/bin/mangohud");
        assert_eq!(args[sep + 3], "/bin/sh");
        assert_eq!(args[sep + 6], sandbox::WRAPPER_NAME);
        assert_eq!(args[sep + 7], "/usr/bin/umu-run");
        assert_eq!(args.last().map(String::as_str), Some("--skip-intro"));

        assert_eq!(env.get("GAMEID").map(String::as_str), Some("umu-870780"));
        assert_eq!(env.get("MANGOHUD").map(String::as_str), Some("1"));
        assert!(env.contains_key("MANGOHUD_CONFIGFILE"));
        assert_eq!(env.get("LSFGVK_ENV").map(String::as_str), Some("1"));
        assert_eq!(
            env.get("WINEDLLOVERRIDES").map(String::as_str),
            Some("dxgi=n,b;d3dcompiler_47=n,b")
        );
        assert_eq!(
            env.get("WINEDEBUG").map(String::as_str),
            Some(diagnostics::WINEDEBUG_DIAGNOSTIC)
        );
        assert_eq!(env.get("PROTON_DLSS_UPGRADE").map(String::as_str), Some("1"));
        assert_eq!(env.get("NVPRESENT_ENABLE_SMOOTH_MOTION").map(String::as_str), Some("1"));
        assert_eq!(env.get("CUSTOM_FLAG").map(String::as_str), Some("yes"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn apply_tuning_swaps_runner_and_forwards_env_for_flatpak_steam_proton() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let cache = dir.path().join("cache");
        let game_dir = dir.path().join("game");
        std::fs::create_dir_all(&game_dir).unwrap();
        let game = sample_game(&game_dir);

        let ge_root = data.join("proton/GE-Proton11-17");
        std::fs::create_dir_all(&ge_root).unwrap();
        std::fs::write(ge_root.join("proton"), "#!/bin/sh\n").unwrap();

        let base = ActionTarget::Command {
            program: "/app/bin/flatpak".into(),
            args: vec![
                "run".into(),
                "--command=/steam/SteamLinuxRuntime_4/run".into(),
                "--cwd=/game".into(),
                "--env=STEAM_COMPAT_DATA_PATH=/steam/compatdata/12345".into(),
                "--env=STEAM_COMPAT_CLIENT_INSTALL_PATH=/steam".into(),
                "--env=SteamAppId=12345".into(),
                "com.valvesoftware.Steam".into(),
                "--".into(),
                "/steam/Proton - Experimental/proton".into(),
                "runinprefix".into(),
                game_dir.join("game.exe").to_string_lossy().into_owned(),
            ],
            env: BTreeMap::new(),
            cwd: None,
        };

        let mut tuning = GameTuning::default();
        tuning.runner = Some("GE-Proton11-17".into());
        tuning.wayland = Some(true);
        tuning.low_latency = Some(true);
        tuning.mangohud.mode = MangoHudGameMode::Enabled;
        tuning.mangohud.preset = Some(MangoHudPreset::Minimal);

        let proton_mgr = ProtonManager::with_system_scan(&data, false);
        let mangohud_store = MangoHudStore::new(&data);
        let tools = ToolAvailability {
            gamescope: None,
            gamemoderun: Some("/usr/bin/gamemoderun".into()),
            gamemode_state: gamemode::GameModeInstallState::System,
            mesa_anti_lag: true,
            mangohud: Some("/data/tools/mangohud/usr/bin/mangohud".into()),
            bwrap: None,
            lsfg: lsfg::LsfgInstall::default(),
            gpus: vec![gpu::DetectedGpu {
                pci_slot: "0000:03:00.0".into(),
                vendor_id: gpu::PCI_AMD,
                device_id: 0x73bf,
                vendor: gpu::GpuVendor::Amd,
                name: "AMD".into(),
                primary: true,
            }],
        };

        let prepared = apply_tuning(
            &base,
            &game,
            &tuning,
            &GlobalLaunchDefaults::default(),
            &data,
            &cache,
            &proton_mgr,
            &mangohud_store,
            &tools,
        )
        .unwrap();

        let ActionTarget::Command { program, args, .. } = prepared.target else {
            panic!("expected command");
        };
        assert_eq!(program, "/usr/bin/gamemoderun");
        assert_eq!(args[0], "/app/bin/flatpak");
        let app_idx = args.iter().position(|a| a == "com.valvesoftware.Steam").unwrap();
        let sep = args.iter().position(|a| a == "--").unwrap();
        assert_eq!(args[sep + 1], ge_root.join("proton").to_string_lossy());
        assert_eq!(args[sep + 2], "runinprefix");
        assert!(args[..app_idx].contains(&"--env=PROTON_ENABLE_WAYLAND=1".to_owned()));
        assert!(args[..app_idx].contains(&"--env=ENABLE_LAYER_MESA_ANTI_LAG=1".to_owned()));
        assert!(args[..app_idx].contains(&"--env=DXVK_CONFIG=dxgi.maxFrameLatency = 1".to_owned()));
        assert!(args[..app_idx].contains(&"--env=MANGOHUD=1".to_owned()));
        assert!(args[..app_idx]
            .iter()
            .any(|a| a.starts_with("--env=MANGOHUD_CONFIG=") && a.contains("fps")));
        assert_eq!(
            prepared.prefix.as_deref(),
            Some(Path::new("/steam/compatdata/12345"))
        );

        let missing_gm_tools = ToolAvailability {
            gamemoderun: None,
            gamemode_state: gamemode::GameModeInstallState::NotInstalled,
            ..tools
        };
        let fallback = apply_tuning(
            &base,
            &game,
            &tuning,
            &GlobalLaunchDefaults::default(),
            &data,
            &cache,
            &proton_mgr,
            &mangohud_store,
            &missing_gm_tools,
        )
        .unwrap();
        let ActionTarget::Command { program: fallback_prog, .. } = fallback.target else {
            panic!("expected command");
        };
        assert_eq!(fallback_prog, "/app/bin/flatpak");

        let mut custom_prefix_tuning = tuning.clone();
        let fresh_prefix = dir.path().join("fresh_prefix");
        custom_prefix_tuning.wine_prefix = Some(fresh_prefix.to_string_lossy().into_owned());
        let custom_prepared = apply_tuning(
            &base,
            &game,
            &custom_prefix_tuning,
            &GlobalLaunchDefaults::default(),
            &data,
            &cache,
            &proton_mgr,
            &mangohud_store,
            &missing_gm_tools,
        )
        .unwrap();
        let ActionTarget::Command {
            args: custom_args, ..
        } = custom_prepared.target
        else {
            panic!("expected command");
        };
        let custom_sep = custom_args.iter().position(|a| a == "--").unwrap();
        assert_eq!(custom_args[custom_sep + 2], "waitforexitandrun");
    }
}
