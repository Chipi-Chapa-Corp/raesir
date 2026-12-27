use crate::{
    catalog,
    discovery::{self, Location},
    model::*,
    platform, steam,
};
use std::path::{Path, PathBuf};

pub fn wine(prefix: &Location, exe: &Path, args: Vec<String>) -> Option<GameAction> {
    if !prefix.local || !exe.is_file() {
        return None;
    }
    let mut program = discovery::program("wine");
    let mut proton = None;
    let mut steam_root = None;
    let mut steam_apps = None;
    if prefix.client == "Proton"
        && let Some(apps) = prefix
            .path
            .ancestors()
            .find(|p| p.file_name().is_some_and(|s| s == "steamapps"))
    {
        steam_apps = Some(apps.to_path_buf());
        steam_root = steam_client_root(apps);
        proton = remembered_proton(&prefix.path).or_else(|| {
            discovery::children(&apps.join("common"))
                .into_iter()
                .filter(|p| {
                    p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("Proton"))
                })
                .map(|p| p.join("proton"))
                .find(|p| p.is_file())
        });
    }
    if let Some(home) = platform::home() {
        for root in [
            home.join(".config/heroic"),
            home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"),
        ] {
            for file in std::fs::read_dir(root.join("GamesConfig"))
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .take(512)
            {
                let Ok(value) = discovery::json(&file.path()) else {
                    continue;
                };
                for row in value.as_object().into_iter().flat_map(|m| m.values()) {
                    if row
                        .get("winePrefix")
                        .and_then(|v| v.as_str())
                        .is_some_and(|p| {
                            crate::epic::key(Path::new(p)) == crate::epic::key(&prefix.path)
                        })
                        && let Some(bin) = row.pointer("/wineVersion/bin").and_then(|v| v.as_str())
                    {
                        if row.pointer("/wineVersion/type").and_then(|v| v.as_str())
                            == Some("proton")
                        {
                            proton = Some(PathBuf::from(bin));
                        } else if Path::new(bin).is_file() {
                            program = Some(bin.into());
                        }
                    }
                }
            }
        }
    }
    let mut extra_env = std::collections::BTreeMap::new();
    if prefix.client == "Lutris" {
        let (configured, env) = lutris_runner(&prefix.path)?;
        program = Some(configured);
        extra_env = env;
    }
    let mut values = vec![exe.to_string_lossy().into_owned()];
    values.extend(args);
    let mut action = if let Some(proton) = proton {
        if let Some(umu) = discovery::program("umu-run") {
            let mut action = catalog::command("Proton", umu, values);
            if let ActionTarget::Command { env, .. } = &mut action.target {
                env.insert(
                    "PROTONPATH".into(),
                    proton.parent()?.to_string_lossy().into(),
                );
                env.insert("GAMEID".into(), "umu-default".into());
            }
            action
        } else if prefix.client == "Proton" {
            values.insert(0, "run".into());
            let sniper = steam_apps
                .as_deref()
                .map(|apps| apps.join("common/SteamLinuxRuntime_sniper/run"))
                .filter(|p| p.is_file());
            let mut action = if let Some(sniper) = sniper {
                let mut wrapped = vec!["--".into(), proton.to_string_lossy().into()];
                wrapped.extend(values);
                catalog::command("Proton", sniper.to_string_lossy().into(), wrapped)
            } else {
                catalog::command("Proton", proton.to_string_lossy().into(), values)
            };
            if let ActionTarget::Command { env, .. } = &mut action.target {
                env.insert(
                    "STEAM_COMPAT_DATA_PATH".into(),
                    prefix.path.parent()?.to_string_lossy().into(),
                );
                if let Some(root) = steam_root {
                    env.insert(
                        "STEAM_COMPAT_CLIENT_INSTALL_PATH".into(),
                        root.to_string_lossy().into(),
                    );
                }
            }
            action
        } else {
            return None;
        }
    } else {
        catalog::command(&prefix.client, program?, values)
    };
    if let ActionTarget::Command { env, .. } = &mut action.target {
        env.extend(extra_env);
        env.insert("WINEPREFIX".into(), prefix.path.to_string_lossy().into());
    }
    Some(action)
}

pub(crate) fn steam_shortcut_action(prefix: &Location) -> Option<GameAction> {
    if !prefix.local || prefix.os != Os::host() || prefix.client != "Proton" {
        return None;
    }
    let appid = prefix
        .path
        .parent()?
        .file_name()?
        .to_str()?
        .parse::<u32>()
        .ok()?;
    let apps = prefix
        .path
        .ancestors()
        .find(|p| p.file_name().is_some_and(|s| s == "steamapps"))?;
    let steam_root = steam_client_root(apps)?;
    if !steam_shortcut_exists(&steam_root, appid) {
        return None;
    }
    let game_id = ((appid as u64) << 32) | 0x0200_0000;
    crate::client_control::shortcut_launch_action(&steam_root, game_id)
}

pub(crate) fn steam_proton_game(prefix: &Location, exe: &Path) -> Option<GameAction> {
    if !prefix.local
        || prefix.os != Os::host()
        || prefix.client != "Proton"
        || !prefix.path.is_dir()
        || !exe.is_file()
    {
        return None;
    }
    let compat = prefix.path.parent()?;
    let appid = compat.file_name()?.to_str()?.parse::<u32>().ok()?;
    let apps = prefix.path.ancestors().find(|p| p.ends_with("steamapps"))?;
    let root = steam_client_root(apps)?;
    let proton = remembered_proton(&prefix.path)?;
    let manifest = steam::read_text(&proton.parent()?.join("toolmanifest.vdf")).ok()?;
    let runtime_id = crate::vdf::parse(&manifest)
        .ok()?
        .get("manifest")?
        .field("require_tool_appid")?
        .parse::<u32>()
        .ok()?;
    let runtime = crate::steam_control::installed_app_dir(&root, runtime_id)?.join("run");
    if !runtime.is_file() {
        return None;
    }
    let cwd = exe.parent()?.to_str()?.to_owned();
    let env = [
        ("STEAM_COMPAT_DATA_PATH", compat.to_str()?.to_owned()),
        (
            "STEAM_COMPAT_CLIENT_INSTALL_PATH",
            root.to_str()?.to_owned(),
        ),
        ("SteamAppId", appid.to_string()),
    ];
    // The existing prefix was initialized by Steam. Keep its configuration and drive mappings.
    let args = ["--", proton.to_str()?, "runinprefix", exe.to_str()?].map(str::to_owned);
    if root
        .components()
        .any(|part| part.as_os_str() == "com.valvesoftware.Steam")
    {
        // Environment passed as options reaches Steam even when Raesir's Flatpak
        // invokes the host's flatpak command through its forwarding helper.
        let mut command = vec![
            "run".into(),
            format!("--command={}", runtime.to_str()?),
            format!("--cwd={cwd}"),
        ];
        command.extend(env.map(|(key, value)| format!("--env={key}={value}")));
        command.push("com.valvesoftware.Steam".into());
        command.extend(args);
        return Some(catalog::command(
            "Proton",
            discovery::program("flatpak")?,
            command,
        ));
    }
    let mut action = catalog::command("Proton", runtime.to_str()?.to_owned(), args.into());
    if let ActionTarget::Command {
        env: vars,
        cwd: working,
        ..
    } = &mut action.target
    {
        vars.extend(env.map(|(key, value)| (key.to_owned(), value)));
        *working = Some(cwd);
    }
    Some(action)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrefixCleanup {
    pub cleaned: bool,
    pub remaining: usize,
}

#[cfg(target_os = "linux")]
pub(crate) enum PreparedLaunch {
    Direct(ActionTarget),
    ReusedContainer {
        target: ActionTarget,
        fallback: ActionTarget,
        compat: String,
    },
}

#[cfg(target_os = "linux")]
struct ProtonLaunchSpec {
    wrapper: Vec<String>,
    program: String,
    compat: String,
    flatpak_app: Option<String>,
    expected_wineserver: Option<String>,
    cwd: Option<String>,
    launch_env: std::collections::BTreeMap<String, String>,
    inner_args: Vec<String>,
}

#[cfg(target_os = "linux")]
fn proton_wineserver_in_root(root: &Path) -> Option<PathBuf> {
    ["files/bin/wineserver", "dist/bin/wineserver"]
        .into_iter()
        .map(|rel| root.join(rel))
        .find(|p| p.is_file())
}

#[cfg(target_os = "linux")]
fn expected_wineserver_from_command(
    program: &str,
    args: &[String],
    env: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    if let Some(server) = env
        .get("WINESERVER")
        .map(Path::new)
        .filter(|p| p.is_file())
    {
        return Some(server.to_string_lossy().into_owned());
    }
    if let Some(root) = env.get("PROTONPATH")
        && let Some(server) = proton_wineserver_in_root(Path::new(root))
    {
        return Some(server.to_string_lossy().into_owned());
    }
    for token in std::iter::once(program).chain(args.iter().map(String::as_str)) {
        let path = Path::new(token);
        match path.file_name().and_then(|n| n.to_str()) {
            Some("proton") => {
                if let Some(root) = path.parent()
                    && let Some(server) = proton_wineserver_in_root(root)
                {
                    return Some(server.to_string_lossy().into_owned());
                }
            }
            Some("wine" | "wine64") => {
                let sibling = path.with_file_name("wineserver");
                if sibling.is_file() {
                    return Some(sibling.to_string_lossy().into_owned());
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(target_os = "linux")]
const FLATPAK_STEAM_PV_WRAPPER: &str = "\
orig_xrd=\"${XDG_RUNTIME_DIR:-/run/user/$(id -u)}\"\n\
iso_xrd=\"$orig_xrd/raesir-pv/$1\"\n\
runtime=\"$2\"\n\
shift 2\n\
mkdir -p \"$iso_xrd\"\n\
XDG_RUNTIME_DIR=\"$iso_xrd\" exec \"$runtime\" -- /usr/bin/env XDG_RUNTIME_DIR=\"$orig_xrd\" \"$@\"";

#[cfg(target_os = "linux")]
fn pv_runtime_key(compat: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in compat.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let label: String = Path::new(compat)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    if label.is_empty() {
        format!("{hash:016x}")
    } else {
        format!("{label}-{hash:016x}")
    }
}

#[cfg(target_os = "linux")]
fn split_flatpak_run<'a>(
    program: &'a str,
    args: &'a [String],
) -> Option<(Vec<String>, &'a str, &'a [String])> {
    if Path::new(program)
        .file_name()
        .is_some_and(|n| n == "flatpak")
        && args.first().map(String::as_str) == Some("run")
    {
        return Some((Vec::new(), program, args));
    }
    let mut idx = 0;
    let mut current = program;
    loop {
        let name = Path::new(current).file_name().and_then(|n| n.to_str())?;
        if name == "gamemoderun" {
            let next = args.get(idx)?;
            if Path::new(next).file_name().is_some_and(|n| n == "flatpak")
                && args.get(idx + 1).map(String::as_str) == Some("run")
            {
                let mut wrapper = Vec::with_capacity(idx + 1);
                wrapper.push(program.to_owned());
                wrapper.extend_from_slice(&args[..idx]);
                return Some((wrapper, next.as_str(), &args[idx + 1..]));
            }
            current = next.as_str();
            idx += 1;
        } else if name == "gamescope" {
            let sep = args[idx..].iter().position(|a| a == "--")? + idx;
            let next = args.get(sep + 1)?;
            if Path::new(next).file_name().is_some_and(|n| n == "flatpak")
                && args.get(sep + 2).map(String::as_str) == Some("run")
            {
                let mut wrapper = Vec::with_capacity(sep + 2);
                wrapper.push(program.to_owned());
                wrapper.extend_from_slice(&args[..=sep]);
                return Some((wrapper, next.as_str(), &args[sep + 2..]));
            }
            current = next.as_str();
            idx = sep + 2;
        } else {
            return None;
        }
    }
}

#[cfg(target_os = "linux")]
fn is_steam_linux_runtime(command: &str) -> bool {
    command.contains("SteamLinuxRuntime") || command.contains("pressure-vessel")
}

#[cfg(target_os = "linux")]
fn isolate_flatpak_steam_runtime(target: &ActionTarget, compat: &str) -> ActionTarget {
    let ActionTarget::Command {
        program,
        args,
        env,
        cwd,
    } = target
    else {
        return target.clone();
    };
    let Some((wrapper, flatpak_program, flatpak_args)) = split_flatpak_run(program, args) else {
        return target.clone();
    };
    let Some(sep) = flatpak_args.iter().position(|arg| arg == "--") else {
        return target.clone();
    };
    let Some(app_idx) = flatpak_args[..sep]
        .iter()
        .enumerate()
        .skip(1)
        .rfind(|(_, arg)| !arg.starts_with('-'))
        .map(|(idx, _)| idx)
    else {
        return target.clone();
    };
    if flatpak_args[app_idx] != "com.valvesoftware.Steam" || sep != app_idx + 1 {
        return target.clone();
    }
    let inner_args = &flatpak_args[sep + 1..];
    if inner_args.is_empty() {
        return target.clone();
    }
    let Some(cmd_idx) = flatpak_args[1..app_idx]
        .iter()
        .position(|arg| arg.starts_with("--command="))
        .map(|idx| idx + 1)
    else {
        return target.clone();
    };
    let runtime = &flatpak_args[cmd_idx]["--command=".len()..];
    if !is_steam_linux_runtime(runtime) {
        return target.clone();
    }

    let mut rewritten = flatpak_args[..=app_idx].to_vec();
    rewritten[cmd_idx] = "--command=/bin/sh".into();
    rewritten.push("-c".into());
    rewritten.push(FLATPAK_STEAM_PV_WRAPPER.into());
    rewritten.push("raesir-pv".into());
    rewritten.push(pv_runtime_key(compat));
    rewritten.push(runtime.to_owned());
    rewritten.extend(inner_args.iter().cloned());

    if let Some(wrapper_prog) = wrapper.first() {
        let mut wrapped = wrapper[1..].to_vec();
        wrapped.push(flatpak_program.to_owned());
        wrapped.extend(rewritten);
        return ActionTarget::Command {
            program: wrapper_prog.clone(),
            args: wrapped,
            env: env.clone(),
            cwd: cwd.clone(),
        };
    }
    ActionTarget::Command {
        program: flatpak_program.to_owned(),
        args: rewritten,
        env: env.clone(),
        cwd: cwd.clone(),
    }
}

#[cfg(target_os = "linux")]
fn parse_proton_launch(target: &ActionTarget) -> Option<ProtonLaunchSpec> {
    let ActionTarget::Command {
        program,
        args,
        env,
        cwd,
    } = target
    else {
        return None;
    };
    let expected_wineserver = expected_wineserver_from_command(program, args, env);
    if let Some((wrapper, effective_program, effective_args)) = split_flatpak_run(program, args) {
        let sep = effective_args.iter().position(|arg| arg == "--")?;
        let app = effective_args[..sep]
            .iter()
            .skip(1)
            .rfind(|arg| !arg.starts_with('-'))?
            .clone();
        if app != "com.valvesoftware.Steam" {
            return None;
        }
        let mut launch_env = std::collections::BTreeMap::new();
        let mut parsed_cwd = None;
        for arg in &effective_args[1..sep] {
            if let Some(value) = arg.strip_prefix("--cwd=") {
                parsed_cwd = Some(value.to_owned());
            } else if let Some(pair) = arg.strip_prefix("--env=")
                && let Some((key, value)) = pair.split_once('=')
            {
                launch_env.insert(key.to_owned(), value.to_owned());
            }
        }
        let compat = launch_env.get("STEAM_COMPAT_DATA_PATH")?.clone();
        let inner_args = effective_args[sep + 1..].to_vec();
        if inner_args.is_empty() {
            return None;
        }
        return Some(ProtonLaunchSpec {
            wrapper,
            program: effective_program.to_owned(),
            compat,
            flatpak_app: Some(app),
            expected_wineserver,
            cwd: parsed_cwd.or_else(|| cwd.clone()),
            launch_env,
            inner_args,
        });
    }
    let (wrapper, effective_program, effective_args) =
        if Path::new(program)
            .file_name()
            .is_some_and(|n| n == "gamemoderun")
            && let Some((first, rest)) = args.split_first()
        {
            (vec![program.clone()], first.as_str(), rest)
        } else {
            (Vec::new(), program.as_str(), args.as_slice())
        };
    let compat = env
        .get("STEAM_COMPAT_DATA_PATH")
        .or_else(|| env.get("WINEPREFIX"))
        .cloned()
        .or_else(|| {
            effective_args.iter().rev().find_map(|arg| {
                arg.strip_prefix("--env=STEAM_COMPAT_DATA_PATH=")
                    .or_else(|| arg.strip_prefix("--env=WINEPREFIX="))
                    .map(str::to_owned)
            })
        })?;
    Some(ProtonLaunchSpec {
        wrapper,
        program: effective_program.to_owned(),
        compat,
        flatpak_app: None,
        expected_wineserver,
        cwd: cwd.clone(),
        launch_env: env.clone(),
        inner_args: Vec::new(),
    })
}

#[cfg(target_os = "linux")]
fn build_enter_target(
    spec: &ProtonLaunchSpec,
    instance: &str,
    container_env: &std::collections::BTreeMap<String, String>,
) -> ActionTarget {
    let mut merged = container_env.clone();
    merged.extend(spec.launch_env.clone());
    let mut args = vec![
        "enter".into(),
        instance.into(),
        "/usr/bin/env".into(),
        "-i".into(),
    ];
    for (key, value) in merged {
        args.push(format!("{key}={value}"));
    }
    if let Some(dir) = &spec.cwd {
        args.extend([
            "/bin/sh".into(),
            "-c".into(),
            r#"cd "$1" && shift && exec "$@""#.into(),
            "sh".into(),
            dir.clone(),
        ]);
    }
    args.extend(spec.inner_args.iter().cloned());
    if let Some(wrapper_prog) = spec.wrapper.first() {
        let mut wrapped = spec.wrapper[1..].to_vec();
        wrapped.push(spec.program.clone());
        wrapped.extend(args);
        return ActionTarget::Command {
            program: wrapper_prog.clone(),
            args: wrapped,
            env: std::collections::BTreeMap::new(),
            cwd: None,
        };
    }
    ActionTarget::Command {
        program: spec.program.clone(),
        args,
        env: std::collections::BTreeMap::new(),
        cwd: None,
    }
}

#[cfg(target_os = "linux")]
#[derive(serde::Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum PrefixDecision {
    LaunchFresh {
        #[serde(default)]
        cleaned: bool,
        #[serde(default)]
        remaining: usize,
    },
    EnterContainer {
        instance: String,
        #[serde(default)]
        env: std::collections::BTreeMap<String, String>,
    },
    Error {
        message: String,
    },
}

#[cfg(target_os = "linux")]
fn query_proton_prefix(
    compat: &str,
    flatpak_app: Option<&str>,
    expected_wineserver: Option<&str>,
    inspect_only: bool,
    force_cleanup: bool,
) -> Result<PrefixDecision, String> {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let input = serde_json::to_vec(&serde_json::json!({
        "compat": compat,
        "flatpak_app": flatpak_app,
        "expected_wineserver": expected_wineserver,
        "inspect_only": inspect_only,
        "force_cleanup": force_cleanup,
    }))
    .map_err(|e| e.to_string())?;
    let mut command = if Path::new("/.flatpak-info").is_file() {
        let mut command = Command::new("flatpak-spawn");
        command.args(["--host", "python3"]);
        command
    } else {
        Command::new("python3")
    };
    let mut child = command
        .args(["-I", "-c", include_str!("runtime/proton_prefix.py")])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not inspect the Proton prefix: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&input);
    }
    let response = child.wait_with_output().map_err(|e| e.to_string())?;
    let mut value: serde_json::Value = serde_json::from_slice(&response.stdout)
        .map_err(|_| "Proton prefix check returned an invalid response")?;
    if let Some(error) = value["error"].as_str() {
        return Err(error.into());
    }
    serde_json::from_value(value["data"].take())
        .map_err(|_| "Proton prefix check returned an unexpected decision".into())
}

/// Prepare a Steam Proton launch before spawning it: clean up dead, orphaned,
/// or version-mismatched prefix containers and reuse a healthy running Flatpak
/// Steam container for the same prefix so Wine never collides across versions
/// or PID namespaces.
#[cfg(target_os = "linux")]
pub(crate) fn prepare_proton_launch(target: &ActionTarget) -> Result<PreparedLaunch, String> {
    let Some(spec) = parse_proton_launch(target) else {
        return Ok(PreparedLaunch::Direct(target.clone()));
    };
    let fresh = isolate_flatpak_steam_runtime(target, &spec.compat);
    let Ok(decision) = query_proton_prefix(
        &spec.compat,
        spec.flatpak_app.as_deref(),
        spec.expected_wineserver.as_deref(),
        false,
        false,
    ) else {
        return Ok(PreparedLaunch::Direct(fresh));
    };
    match decision {
        PrefixDecision::LaunchFresh { .. } => Ok(PreparedLaunch::Direct(fresh)),
        PrefixDecision::EnterContainer { instance, env } => Ok(PreparedLaunch::ReusedContainer {
            target: build_enter_target(&spec, &instance, &env),
            fallback: fresh,
            compat: spec.compat,
        }),
        PrefixDecision::Error { message } => Err(message),
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn reused_container_gone(compat: &str) -> bool {
    matches!(
        query_proton_prefix(compat, Some("com.valvesoftware.Steam"), None, true, false),
        Ok(PrefixDecision::LaunchFresh { .. })
    )
}

#[cfg(target_os = "linux")]
pub fn stop_prefix_wineserver(prefix: &Path) -> Result<PrefixCleanup, String> {
    match query_proton_prefix(&prefix.to_string_lossy(), None, None, false, true)? {
        PrefixDecision::LaunchFresh { cleaned, remaining } => {
            Ok(PrefixCleanup { cleaned, remaining })
        }
        PrefixDecision::Error { message } => Err(message),
        PrefixDecision::EnterContainer { .. } => Ok(PrefixCleanup::default()),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn stop_prefix_wineserver(_prefix: &Path) -> Result<PrefixCleanup, String> {
    Ok(PrefixCleanup::default())
}

#[cfg(target_os = "linux")]
pub fn ensure_compatible_wineserver(
    prefix: &Path,
    expected_wineserver: Option<&Path>,
) -> Result<PrefixCleanup, String> {
    let expected = expected_wineserver.map(|p| p.to_string_lossy().into_owned());
    match query_proton_prefix(
        &prefix.to_string_lossy(),
        None,
        expected.as_deref(),
        false,
        false,
    )? {
        PrefixDecision::LaunchFresh { cleaned, remaining } => {
            Ok(PrefixCleanup { cleaned, remaining })
        }
        PrefixDecision::Error { message } => Err(message),
        PrefixDecision::EnterContainer { .. } => Ok(PrefixCleanup::default()),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn ensure_compatible_wineserver(
    _prefix: &Path,
    _expected_wineserver: Option<&Path>,
) -> Result<PrefixCleanup, String> {
    Ok(PrefixCleanup::default())
}

fn steam_shortcut_exists(steam_root: &Path, appid: u32) -> bool {
    let target = appid.to_le_bytes();
    std::fs::read_dir(steam_root.join("userdata"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .take(64)
        .any(|entry| {
            std::fs::read(entry.path().join("config/shortcuts.vdf"))
                .ok()
                .is_some_and(|bytes| shortcuts_vdf_has_appid(&bytes, target))
        })
}

fn shortcuts_vdf_has_appid(bytes: &[u8], target: [u8; 4]) -> bool {
    bytes.windows(11).any(|w| {
        w[0] == 0x02
            && w[1..6].eq_ignore_ascii_case(b"appid")
            && w[6] == 0x00
            && w[7..11] == target
    })
}

pub fn steam_client_root(apps: &Path) -> Option<PathBuf> {
    let canonical_apps = apps.canonicalize().ok()?;
    apps.parent()
        .filter(|p| crate::steam_control::client_library_path(p).is_some())
        .map(Path::to_path_buf)
        .or_else(|| {
            platform::local_sources()
                .into_iter()
                .map(|s| PathBuf::from(s.path))
                .find(|p| {
                    crate::steam_control::libraries(p)
                        .iter()
                        .any(|(_, library)| {
                            library.join("steamapps").canonicalize().ok().as_ref()
                                == Some(&canonical_apps)
                        })
                })
        })
        .or_else(|| apps.parent().map(Path::to_path_buf))
}

pub fn matches(prefix: &Location, game: &LibraryGame, report: &Report) -> bool {
    if prefix.local && !catalog::local(&game.installations) {
        let sources = match game.store.as_str() {
            "ea" => report
                .ea
                .games
                .iter()
                .find(|g| g.id == game.id)
                .map(|g| &g.library_sources),
            "epic" => report
                .epic
                .games
                .iter()
                .find(|g| g.app_name == game.id)
                .map(|g| &g.library_sources),
            _ => None,
        };
        if Path::new(&game.source).starts_with(&prefix.path)
            || sources.is_some_and(|sources| {
                sources
                    .iter()
                    .any(|source| Path::new(source).starts_with(&prefix.path))
            })
        {
            return true;
        }
    }
    if game.installations.iter().any(|i| {
        i.os == Os::host()
            && (Path::new(&i.path).starts_with(&prefix.path)
                || Path::new(&i.library).starts_with(&prefix.path))
    }) {
        return true;
    }
    let ini = prefix
        .path
        .join("drive_c/ProgramData/EA Desktop/machine.ini");
    if let Ok(text) = steam::read_text(&ini) {
        for line in text.lines() {
            if let Some((key, value)) = line.split_once('=')
                && key.trim().eq_ignore_ascii_case("downloadinplacedir")
                && let Some(path) =
                    discovery::resolve(value.trim().trim_matches('"'), prefix, report)
                && game
                    .installations
                    .iter()
                    .any(|i| i.os == Os::host() && Path::new(&i.path).starts_with(&path))
            {
                return true;
            }
        }
    }
    false
}

fn remembered_proton(prefix: &Path) -> Option<PathBuf> {
    let text = steam::read_text(&prefix.parent()?.join("config_info")).ok()?;
    for line in text.lines().filter(|s| s.starts_with('/')) {
        for parent in Path::new(line).ancestors().take(6) {
            let script = parent.join("proton");
            if script.is_file() {
                return Some(script);
            }
        }
    }
    None
}

fn lutris_runner(prefix: &Path) -> Option<(String, std::collections::BTreeMap<String, String>)> {
    let home = platform::home()?;
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    for file in std::fs::read_dir(config.join("lutris/games"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .take(2048)
    {
        let Ok(text) = steam::read_text(&file.path()) else {
            continue;
        };
        let Ok(value) = serde_yaml_ng::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let Some(raw) = value.pointer("/game/prefix").and_then(|v| v.as_str()) else {
            continue;
        };
        let path = raw
            .strip_prefix("~/")
            .map(|p| home.join(p))
            .unwrap_or_else(|| PathBuf::from(raw));
        if crate::epic::key(&path) != crate::epic::key(prefix) {
            continue;
        }
        let version = value.pointer("/wine/version").and_then(|v| v.as_str())?;
        let program = match version {
            "system" => discovery::program("wine")?,
            "custom" => value
                .pointer("/wine/custom_wine_path")
                .and_then(|v| v.as_str())?
                .into(),
            name if !name.contains(['/', '\\']) && !name.contains("..") => data
                .join("lutris/runners/wine")
                .join(name)
                .join("bin/wine")
                .to_string_lossy()
                .into(),
            _ => return None,
        };
        if !Path::new(&program).is_file() {
            return None;
        }
        let env = value
            .pointer("/system/env")
            .and_then(|v| v.as_object())
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.into())))
            .collect();
        return Some((program, env));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstalled_games_match_their_local_client_profile_without_changing_installed_routing() {
        let mut report = crate::steam::scan_sources(
            &[],
            &[],
            &[],
            &OwnedLibrary::default(),
            None,
            vec![],
            vec![],
        );
        let mut prefix = Location {
            path: "/fixture/prefix".into(),
            os: Os::host(),
            local: true,
            client: "Proton".into(),
            drive_c: None,
        };
        let mut game = catalog::entry(
            "ubisoft",
            "42",
            "Game",
            vec![],
            "/fixture/prefix/drive_c/users/user/cache/configurations",
        );
        assert!(matches(&prefix, &game, &report));
        prefix.local = false;
        assert!(!matches(&prefix, &game, &report));
        prefix.local = true;
        game.store = "epic".into();
        game.source = "epic".into();
        report.epic.games.push(EpicGame {
            app_name: game.id.clone(),
            title: game.title.clone(),
            native_app: None,
            installations: vec![],
            library_sources: vec!["/fixture/prefix/drive_c/profile".into()],
        });
        assert!(matches(&prefix, &game, &report));
        game.installations.push(Installation {
            library: "/another/prefix/profile".into(),
            path: "/another/prefix/game".into(),
            os: Os::host(),
            state: "installed".into(),
            last_seen: 0,
        });
        assert!(!matches(&prefix, &game, &report));
    }

    #[test]
    fn proton_reuses_the_runner_recorded_by_the_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let runner = dir.path().join("selected-proton");
        std::fs::create_dir_all(runner.join("files/share/fonts")).unwrap();
        std::fs::write(runner.join("proton"), "fixture, never executed").unwrap();
        let compat = dir.path().join("compatdata/42");
        std::fs::create_dir_all(compat.join("pfx")).unwrap();
        std::fs::write(
            compat.join("config_info"),
            format!("version\n{}\n", runner.join("files/share/fonts").display()),
        )
        .unwrap();
        assert_eq!(
            remembered_proton(&compat.join("pfx")),
            Some(runner.join("proton"))
        );
        std::fs::remove_file(runner.join("proton")).unwrap();
        assert_eq!(remembered_proton(&compat.join("pfx")), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn steam_shortcut_action_uses_rungameid_and_proton_fallback_uses_sniper() {
        let dir = tempfile::tempdir().unwrap();
        let steam = dir.path().join("Steam");
        let apps = steam.join("steamapps");
        let appid: u32 = 3016445442;
        let compat = apps.join(format!("compatdata/{appid}"));
        let pfx = compat.join("pfx");
        let exe = pfx.join("drive_c/Games/WoT/wgc_api.exe");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"").unwrap();
        std::fs::create_dir_all(steam.join("linux64")).unwrap();
        std::fs::write(steam.join("linux64/steamclient.so"), b"").unwrap();
        std::fs::write(steam.join("steam.sh"), b"").unwrap();

        let proton = apps.join("common/Proton - Experimental/proton");
        let sniper = apps.join("common/SteamLinuxRuntime_sniper/run");
        std::fs::create_dir_all(proton.parent().unwrap()).unwrap();
        std::fs::create_dir_all(sniper.parent().unwrap()).unwrap();
        std::fs::write(&proton, b"").unwrap();
        std::fs::write(&sniper, b"").unwrap();

        let location = Location {
            path: pfx.clone(),
            drive_c: Some(pfx.join("drive_c")),
            os: Os::Linux,
            local: true,
            client: "Proton".into(),
        };

        // Without shortcuts.vdf, no shortcut action; wine() wraps proton via SteamLinuxRuntime_sniper.
        assert!(steam_shortcut_action(&location).is_none());
        let fallback = wine(&location, &exe, vec!["--open".into()]).unwrap();
        let ActionTarget::Command { program, args, .. } = fallback.target else {
            panic!("expected command");
        };
        if discovery::program("umu-run").is_none() {
            assert_eq!(program, sniper.to_string_lossy());
            assert_eq!(args[0], "--");
            assert_eq!(args[1], proton.to_string_lossy());
            assert_eq!(args[2], "run");
        }

        // With shortcuts.vdf entry, steam_shortcut_action emits steam://rungameid/<64-bit id>.
        let shortcuts = steam.join("userdata/123/config/shortcuts.vdf");
        std::fs::create_dir_all(shortcuts.parent().unwrap()).unwrap();
        let mut vdf = b"\x00shortcuts\x00\x000\x00\x02appid\x00".to_vec();
        vdf.extend_from_slice(&appid.to_le_bytes());
        vdf.extend_from_slice(b"\x08\x08");
        std::fs::write(&shortcuts, vdf).unwrap();
        let shortcut = steam_shortcut_action(&location).unwrap();
        let ActionTarget::Command { args, .. } = shortcut.target else {
            panic!("expected command");
        };
        assert_eq!(
            args.last().map(String::as_str),
            Some("steam://rungameid/12955534523591819264")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn proton_launch_parsing_and_container_enter_rewrite() {
        let flatpak_target = ActionTarget::Command {
            program: "/usr/bin/flatpak".into(),
            args: vec![
                "run".into(),
                "--command=/steam/SteamLinuxRuntime_4/run".into(),
                "--cwd=/games/WoT".into(),
                "--env=STEAM_COMPAT_DATA_PATH=/steam/compatdata/3016445442".into(),
                "--env=STEAM_COMPAT_CLIENT_INSTALL_PATH=/steam".into(),
                "--env=SteamAppId=3016445442".into(),
                "com.valvesoftware.Steam".into(),
                "--".into(),
                "/steam/Proton/proton".into(),
                "runinprefix".into(),
                "/games/WoT/WorldOfTanks.exe".into(),
            ],
            env: Default::default(),
            cwd: None,
        };
        let spec = parse_proton_launch(&flatpak_target).unwrap();
        assert_eq!(spec.compat, "/steam/compatdata/3016445442");
        assert_eq!(spec.flatpak_app.as_deref(), Some("com.valvesoftware.Steam"));
        assert_eq!(spec.cwd.as_deref(), Some("/games/WoT"));
        assert_eq!(
            spec.inner_args,
            [
                "/steam/Proton/proton",
                "runinprefix",
                "/games/WoT/WorldOfTanks.exe"
            ]
        );

        let container_env = std::collections::BTreeMap::from([
            ("LD_LIBRARY_PATH".into(), "/pv/lib".into()),
            ("SteamAppId".into(), "999".into()),
        ]);
        let ActionTarget::Command {
            program,
            args,
            env,
            cwd,
        } = build_enter_target(&spec, "3383255703", &container_env)
        else {
            panic!("expected command");
        };
        assert_eq!(program, "/usr/bin/flatpak");
        assert!(env.is_empty());
        assert!(cwd.is_none());
        assert_eq!(args[0], "enter");
        assert_eq!(args[1], "3383255703");
        assert_eq!(args[2], "/usr/bin/env");
        assert_eq!(args[3], "-i");
        assert!(args.iter().any(|a| a == "LD_LIBRARY_PATH=/pv/lib"));
        assert!(args.iter().any(|a| a == "SteamAppId=3016445442"));
        assert!(!args.iter().any(|a| a == "SteamAppId=999"));
        assert_eq!(
            &args[args.len() - 4..],
            [
                "/games/WoT",
                "/steam/Proton/proton",
                "runinprefix",
                "/games/WoT/WorldOfTanks.exe"
            ]
        );

        let wrapped_target = ActionTarget::Command {
            program: "/usr/bin/gamemoderun".into(),
            args: vec![
                "/app/bin/flatpak".into(),
                "run".into(),
                "--command=/steam/SteamLinuxRuntime_4/run".into(),
                "--cwd=/games/WoT".into(),
                "--env=STEAM_COMPAT_DATA_PATH=/steam/compatdata/3016445442".into(),
                "com.valvesoftware.Steam".into(),
                "--".into(),
                "/steam/Proton/proton".into(),
                "runinprefix".into(),
                "/games/WoT/WorldOfTanks.exe".into(),
            ],
            env: Default::default(),
            cwd: None,
        };
        let wrapped_spec = parse_proton_launch(&wrapped_target).unwrap();
        assert_eq!(wrapped_spec.compat, "/steam/compatdata/3016445442");
        assert_eq!(
            wrapped_spec.flatpak_app.as_deref(),
            Some("com.valvesoftware.Steam")
        );
        let ActionTarget::Command {
            program: wrapped_prog,
            args: wrapped_args,
            ..
        } = build_enter_target(&wrapped_spec, "3383255703", &container_env)
        else {
            panic!("expected command");
        };
        assert_eq!(wrapped_prog, "/usr/bin/gamemoderun");
        assert_eq!(wrapped_args[0], "/app/bin/flatpak");
        assert_eq!(wrapped_args[1], "enter");

        let unrelated = ActionTarget::Command {
            program: "/usr/bin/echo".into(),
            args: vec!["hi".into()],
            env: Default::default(),
            cwd: None,
        };
        assert!(parse_proton_launch(&unrelated).is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn proton_prefix_cleans_dead_and_orphaned_processes_without_touching_active_or_other_prefixes() {
        use std::{
            os::unix::process::CommandExt,
            process::{Child, Command},
            time::{Duration, Instant},
        };

        struct Fixture(Child);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let compat = dir.path().join("compatdata/42");
        let pfx = compat.join("pfx");
        let other_compat = dir.path().join("compatdata/99");
        let other_pfx = other_compat.join("pfx");
        std::fs::create_dir_all(&pfx).unwrap();
        std::fs::create_dir_all(&other_pfx).unwrap();

        let seed = dir.path().join("seed");
        let mut seed_child = Fixture(crate::test_process::spawn(&seed));
        let _ = seed_child.0.kill();
        let _ = seed_child.0.wait();
        let loader = dir.path().join("wine64-preloader");
        let wineserver = dir.path().join("wineserver");
        std::fs::hard_link(&seed, &loader).unwrap();
        std::fs::hard_link(&seed, &wineserver).unwrap();

        let other_proton_dir = dir.path().join("other-proton/files/bin");
        std::fs::create_dir_all(&other_proton_dir).unwrap();
        let other_wineserver = other_proton_dir.join("wineserver");
        std::fs::hard_link(&seed, &other_wineserver).unwrap();

        // Unrelated prefix process must never be signaled.
        let mut other = Fixture(
            Command::new(&loader)
                .arg0("C:\\Games\\Other\\other.exe")
                .env("WINEPREFIX", &other_pfx)
                .spawn()
                .unwrap(),
        );

        // 1. Clean prefix -> LaunchFresh without cleaning.
        assert!(matches!(
            query_proton_prefix(compat.to_str().unwrap(), None, None, false, false).unwrap(),
            PrefixDecision::LaunchFresh { cleaned: false, remaining: 0 }
        ));

        // 2. Dead wineserver: wedged Wine process with no wineserver -> cleaned up.
        let mut wedged = Fixture(
            Command::new(&loader)
                .arg0("C:\\Program Files\\Wargaming.net\\GameCenter\\wgc.exe")
                .env("WINEPREFIX", &pfx)
                .spawn()
                .unwrap(),
        );
        assert!(matches!(
            query_proton_prefix(compat.to_str().unwrap(), None, None, false, false).unwrap(),
            PrefixDecision::LaunchFresh { cleaned: true, remaining: 0 }
        ));
        let deadline = Instant::now() + Duration::from_secs(2);
        while wedged.0.try_wait().unwrap().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(wedged.0.try_wait().unwrap().is_some());
        assert!(other.0.try_wait().unwrap().is_none());

        // 3. Orphaned prefix: live wineserver + only cef_subprocess.exe -> cleaned up.
        let mut orphan_server = Fixture(
            Command::new(&wineserver)
                .env("WINEPREFIX", &pfx)
                .spawn()
                .unwrap(),
        );
        let mut orphan_cef = Fixture(
            Command::new(&loader)
                .arg0("C:\\Games\\WoT\\win64\\cef_subprocess.exe")
                .env("WINEPREFIX", &pfx)
                .spawn()
                .unwrap(),
        );
        assert!(matches!(
            query_proton_prefix(compat.to_str().unwrap(), None, None, false, false).unwrap(),
            PrefixDecision::LaunchFresh { cleaned: true, remaining: 0 }
        ));
        let deadline = Instant::now() + Duration::from_secs(2);
        while (orphan_server.0.try_wait().unwrap().is_none()
            || orphan_cef.0.try_wait().unwrap().is_none())
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(orphan_server.0.try_wait().unwrap().is_some());
        assert!(orphan_cef.0.try_wait().unwrap().is_some());
        assert!(other.0.try_wait().unwrap().is_none());

        // 4. Active native prefix with matching wineserver -> kept alive.
        let mut live_server = Fixture(
            Command::new(&wineserver)
                .env("WINEPREFIX", &pfx)
                .spawn()
                .unwrap(),
        );
        let mut live_wgc = Fixture(
            Command::new(&loader)
                .arg0("C:\\Program Files\\Wargaming.net\\GameCenter\\wgc.exe")
                .env("WINEPREFIX", &pfx)
                .spawn()
                .unwrap(),
        );
        assert!(matches!(
            query_proton_prefix(
                compat.to_str().unwrap(),
                None,
                Some(wineserver.to_str().unwrap()),
                false,
                false
            )
            .unwrap(),
            PrefixDecision::LaunchFresh { cleaned: false, remaining: 0 }
        ));
        assert!(live_server.0.try_wait().unwrap().is_none());
        assert!(live_wgc.0.try_wait().unwrap().is_none());
        assert!(other.0.try_wait().unwrap().is_none());

        // 5. Active prefix with a DIFFERENT expected wineserver -> automatically cleaned up.
        assert!(matches!(
            query_proton_prefix(
                compat.to_str().unwrap(),
                None,
                Some(other_wineserver.to_str().unwrap()),
                false,
                false
            )
            .unwrap(),
            PrefixDecision::LaunchFresh { cleaned: true, remaining: 0 }
        ));
        let deadline = Instant::now() + Duration::from_secs(2);
        while (live_server.0.try_wait().unwrap().is_none()
            || live_wgc.0.try_wait().unwrap().is_none())
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(live_server.0.try_wait().unwrap().is_some());
        assert!(live_wgc.0.try_wait().unwrap().is_some());
        assert!(other.0.try_wait().unwrap().is_none());

        // 6. Force cleanup stops an active prefix even when passing /pfx directly,
        // and reports cleaned=false when nothing is running.
        assert_eq!(
            stop_prefix_wineserver(&pfx).unwrap(),
            PrefixCleanup { cleaned: false, remaining: 0 }
        );
        let mut forced_server = Fixture(
            Command::new(&wineserver)
                .env("WINEPREFIX", &pfx)
                .spawn()
                .unwrap(),
        );
        assert_eq!(
            stop_prefix_wineserver(&pfx).unwrap(),
            PrefixCleanup { cleaned: true, remaining: 0 }
        );
        let deadline = Instant::now() + Duration::from_secs(2);
        while forced_server.0.try_wait().unwrap().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(forced_server.0.try_wait().unwrap().is_some());
        assert!(other.0.try_wait().unwrap().is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn parse_proton_launch_extracts_expected_wineserver_from_flatpak_and_umu_commands() {
        let dir = tempfile::tempdir().unwrap();
        let proton_root = dir.path().join("GE-Proton11-17");
        std::fs::create_dir_all(proton_root.join("files/bin")).unwrap();
        let proton_bin = proton_root.join("proton");
        let wineserver = proton_root.join("files/bin/wineserver");
        std::fs::write(&proton_bin, "#!/bin/sh\n").unwrap();
        std::fs::write(&wineserver, "bin").unwrap();

        let flatpak_target = ActionTarget::Command {
            program: "/usr/bin/gamemoderun".into(),
            args: vec![
                "/usr/bin/flatpak".into(),
                "run".into(),
                "--env=STEAM_COMPAT_DATA_PATH=/steam/compatdata/3016445442".into(),
                "com.valvesoftware.Steam".into(),
                "--".into(),
                proton_bin.to_string_lossy().into_owned(),
                "runinprefix".into(),
                "/games/WorldOfTanks.exe".into(),
            ],
            env: std::collections::BTreeMap::new(),
            cwd: None,
        };
        let spec = parse_proton_launch(&flatpak_target).unwrap();
        assert_eq!(spec.compat, "/steam/compatdata/3016445442");
        assert_eq!(spec.flatpak_app.as_deref(), Some("com.valvesoftware.Steam"));
        assert_eq!(
            spec.expected_wineserver.as_deref(),
            Some(wineserver.to_string_lossy().as_ref())
        );

        let umu_target = ActionTarget::Command {
            program: "/usr/bin/umu-run".into(),
            args: vec!["/games/WorldOfTanks.exe".into()],
            env: std::collections::BTreeMap::from([
                ("WINEPREFIX".into(), "/prefixes/wot/pfx".into()),
                ("PROTONPATH".into(), proton_root.to_string_lossy().into_owned()),
            ]),
            cwd: None,
        };
        let umu_spec = parse_proton_launch(&umu_target).unwrap();
        assert_eq!(umu_spec.compat, "/prefixes/wot/pfx");
        assert_eq!(umu_spec.flatpak_app, None);
        assert_eq!(
            umu_spec.expected_wineserver.as_deref(),
            Some(wineserver.to_string_lossy().as_ref())
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn flatpak_steam_runtime_isolation_wraps_direct_and_wrapped_launches_and_restores_xdg_runtime_dir()
    {
        use std::{os::unix::fs::PermissionsExt, process::Command};

        let compat = "/steam/compatdata/3016445442";
        let direct = ActionTarget::Command {
            program: "/usr/bin/flatpak".into(),
            args: vec![
                "run".into(),
                "--command=/steam/SteamLinuxRuntime_4/run".into(),
                "--cwd=/games/WoT".into(),
                format!("--env=STEAM_COMPAT_DATA_PATH={compat}"),
                "--env=SteamAppId=3016445442".into(),
                "com.valvesoftware.Steam".into(),
                "--".into(),
                "/steam/Proton - Experimental/proton".into(),
                "runinprefix".into(),
                "/games/WoT/WorldOfTanks.exe".into(),
            ],
            env: Default::default(),
            cwd: None,
        };

        let isolated = isolate_flatpak_steam_runtime(&direct, compat);
        let ActionTarget::Command {
            program,
            args,
            env,
            cwd,
        } = &isolated
        else {
            panic!("expected command");
        };
        assert_eq!(program, "/usr/bin/flatpak");
        assert!(env.is_empty());
        assert!(cwd.is_none());
        assert_eq!(args[0], "run");
        assert_eq!(args[1], "--command=/bin/sh");
        assert_eq!(args[2], "--cwd=/games/WoT");
        assert_eq!(args[3], format!("--env=STEAM_COMPAT_DATA_PATH={compat}"));
        assert_eq!(args[4], "--env=SteamAppId=3016445442");
        assert_eq!(args[5], "com.valvesoftware.Steam");
        assert_eq!(args[6], "-c");
        assert_eq!(args[7], FLATPAK_STEAM_PV_WRAPPER);
        assert_eq!(args[8], "raesir-pv");
        assert_eq!(args[9], pv_runtime_key(compat));
        assert_eq!(args[10], "/steam/SteamLinuxRuntime_4/run");
        assert_eq!(
            &args[11..],
            [
                "/steam/Proton - Experimental/proton",
                "runinprefix",
                "/games/WoT/WorldOfTanks.exe"
            ]
        );

        assert_eq!(isolate_flatpak_steam_runtime(&isolated, compat), isolated);
        assert_ne!(pv_runtime_key(compat), pv_runtime_key("/steam/compatdata/999"));

        let gamescope_wrapped = ActionTarget::Command {
            program: "/usr/bin/gamescope".into(),
            args: vec![
                "-W".into(),
                "2560".into(),
                "--".into(),
                "/usr/bin/gamemoderun".into(),
                "/app/bin/flatpak".into(),
                "run".into(),
                "--command=/steam/SteamLinuxRuntime_sniper/run".into(),
                format!("--env=STEAM_COMPAT_DATA_PATH={compat}"),
                "com.valvesoftware.Steam".into(),
                "--".into(),
                "/steam/Proton/proton".into(),
                "runinprefix".into(),
                "/games/Game.exe".into(),
            ],
            env: Default::default(),
            cwd: None,
        };
        let gs_spec = parse_proton_launch(&gamescope_wrapped).unwrap();
        assert_eq!(gs_spec.compat, compat);
        assert_eq!(gs_spec.flatpak_app.as_deref(), Some("com.valvesoftware.Steam"));
        let ActionTarget::Command {
            program: gs_prog,
            args: gs_args,
            ..
        } = isolate_flatpak_steam_runtime(&gamescope_wrapped, compat)
        else {
            panic!("expected command");
        };
        assert_eq!(gs_prog, "/usr/bin/gamescope");
        assert_eq!(
            &gs_args[..7],
            [
                "-W",
                "2560",
                "--",
                "/usr/bin/gamemoderun",
                "/app/bin/flatpak",
                "run",
                "--command=/bin/sh",
            ]
        );
        assert_eq!(gs_args[10], FLATPAK_STEAM_PV_WRAPPER);
        assert_eq!(gs_args[13], "/steam/SteamLinuxRuntime_sniper/run");

        let non_runtime = ActionTarget::Command {
            program: "/usr/bin/flatpak".into(),
            args: vec![
                "run".into(),
                "--command=/usr/bin/true".into(),
                "com.valvesoftware.Steam".into(),
                "--".into(),
                "arg".into(),
            ],
            env: Default::default(),
            cwd: None,
        };
        assert_eq!(
            isolate_flatpak_steam_runtime(&non_runtime, compat),
            non_runtime
        );

        let dir = tempfile::tempdir().unwrap();
        let orig_xrd = dir.path().join("xrd");
        std::fs::create_dir_all(&orig_xrd).unwrap();
        let fake_runtime = dir.path().join("SteamLinuxRuntime_4/run");
        std::fs::create_dir_all(fake_runtime.parent().unwrap()).unwrap();
        std::fs::write(
            &fake_runtime,
            "#!/bin/sh\nprintf 'RUNTIME_XRD=%s\\n' \"$XDG_RUNTIME_DIR\"\n[ \"$1\" = \"--\" ] && shift\nexec \"$@\"\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake_runtime).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake_runtime, perms).unwrap();

        let fake_proton = dir.path().join("Proton - Experimental/proton");
        std::fs::create_dir_all(fake_proton.parent().unwrap()).unwrap();
        std::fs::write(
            &fake_proton,
            "#!/bin/sh\nprintf 'INNER_XRD=%s\\nARGS=%s|%s\\n' \"$XDG_RUNTIME_DIR\" \"$1\" \"$2\"\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake_proton).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&fake_proton, perms).unwrap();

        let key = pv_runtime_key(compat);
        let output = Command::new("/bin/sh")
            .env("XDG_RUNTIME_DIR", &orig_xrd)
            .args([
                "-c",
                FLATPAK_STEAM_PV_WRAPPER,
                "raesir-pv",
                &key,
                fake_runtime.to_str().unwrap(),
                fake_proton.to_str().unwrap(),
                "runinprefix",
                "/games/WoT/WorldOfTanks.exe",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "wrapper failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout);
        let expected_iso = orig_xrd.join("raesir-pv").join(&key);
        assert!(expected_iso.is_dir());
        assert!(stdout.contains(&format!("RUNTIME_XRD={}\n", expected_iso.display())));
        assert!(stdout.contains(&format!("INNER_XRD={}\n", orig_xrd.display())));
        assert!(stdout.contains("ARGS=runinprefix|/games/WoT/WorldOfTanks.exe\n"));
    }
}
