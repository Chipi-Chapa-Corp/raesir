use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const ENV_INSIDE: &str = "RAESIR_SANDBOX";
pub const WRAPPER_NAME: &str = "raesir-sandbox";

const WAIT_ALL: &str = r#""$@"; rc=$?; while :; do n=; for p in /proc/[0-9]*; do case ${p#/proc/} in 1|$$) ;; *) n=1; break;; esac; done; [ -z "$n" ] && exit $rc; sleep 1; done"#;
const SESSION: &str = r#"r=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}; w=/nonexistent; case ${WAYLAND_DISPLAY-} in '') ;; /*) w=$WAYLAND_DISPLAY;; *) w=$r/$WAYLAND_DISPLAY;; esac; x=${XAUTHORITY:-/nonexistent}; "#;
const ROOT_LINKS: &str = r#"o=; for l in bin sbin lib lib32 lib64 libx32; do if [ -L "/$l" ]; then o="$o --symlink $(readlink "/$l") /$l"; elif [ -d "/$l" ]; then o="$o --ro-bind /$l /$l"; fi; done; "#;
const DEVICES: &str = r#"v=; for f in /dev/nvidia*; do [ -e "$f" ] && v="$v --dev-bind $f $f"; done; for f in /dev/input/event*; do [ -r "$f" ] || continue; m=$(stat -c %T "$f" 2>/dev/null) || continue; grep -qs '^E:ID_INPUT_JOYSTICK=1' "/run/udev/data/c13:$((0x$m))" && v="$v --dev-bind $f $f"; done; for f in /dev/input/js*; do [ -r "$f" ] && v="$v --dev-bind $f $f"; done; for f in /dev/hidraw*; do [ -r "$f" ] && [ -w "$f" ] && v="$v --dev-bind $f $f"; done; "#;
const RESOLVER: &str = r#"n=; c=$(readlink -f /etc/resolv.conf); case $c in /run/*) n="--ro-bind-try ${c%/*} ${c%/*}";; esac; "#;

const UNSET_VARS: [&str; 13] = [
    "DBUS_SESSION_BUS_ADDRESS",
    "DBUS_SYSTEM_BUS_ADDRESS",
    "SSH_AUTH_SOCK",
    "SSH_AGENT_PID",
    "GPG_AGENT_INFO",
    "GNOME_KEYRING_CONTROL",
    "SESSION_MANAGER",
    "KRB5CCNAME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_STATE_HOME",
    "TMPDIR",
];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub network: bool,
    #[serde(default)]
    pub game_folder: bool,
    #[serde(default)]
    pub shared_folders: bool,
    #[serde(default)]
    pub devices: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_shared_paths: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BwrapInfo {
    pub path: String,
    pub version: (u32, u32, u32),
}

impl BwrapInfo {
    pub fn supported(&self) -> bool {
        self.version >= (0, 5, 0)
    }
}

pub fn detect_bwrap() -> Option<BwrapInfo> {
    if !cfg!(target_os = "linux") || Path::new("/.flatpak-info").is_file() {
        return None;
    }
    let path = crate::discovery::program("bwrap")?;
    let output = Command::new(&path).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let version = parse_bwrap_version(&text).unwrap_or((0, 0, 0));
    Some(BwrapInfo { path, version })
}

pub fn parse_bwrap_version(text: &str) -> Option<(u32, u32, u32)> {
    let token = text
        .split_whitespace()
        .find(|tok| tok.chars().next().is_some_and(|c| c.is_ascii_digit()))?;
    let mut parts = token.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts
        .next()
        .unwrap_or("0")
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(0);
    Some((major, minor, patch))
}

pub fn unavailable_reason() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return Some("Bubblewrap sandbox is only available on Linux.".into());
    }
    if Path::new("/.flatpak-info").is_file() {
        return Some(
            "Bubblewrap cannot nest inside Flatpak (Flatpak already isolates the app).".into(),
        );
    }
    match detect_bwrap() {
        None => Some("bubblewrap (bwrap) is not installed on this system.".into()),
        Some(info) if !info.supported() => Some(format!(
            "bubblewrap {}.{}.{} is too old (0.5.0+ required).",
            info.version.0, info.version.1, info.version.2
        )),
        Some(_) => None,
    }
}

pub fn private_home_dir(data_dir: &Path, owner_key: &str) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(owner_key.as_bytes());
    let digest = hasher.finalize();
    let short: String = digest.iter().take(6).map(|b| format!("{b:02x}")).collect();
    let slug = crate::proton::prefixes::sanitize_key(owner_key);
    let slug_trimmed: String = slug.chars().take(24).collect();
    data_dir.join("sandbox").join(format!("{slug_trimmed}-{short}"))
}

#[derive(Clone, Debug)]
pub struct SandboxBind {
    pub path: PathBuf,
    pub writable: bool,
    pub required: bool,
}

#[derive(Clone, Debug)]
pub struct SandboxPlan {
    pub bwrap_path: String,
    pub host_home: PathBuf,
    pub private_home: PathBuf,
    pub binds: Vec<SandboxBind>,
    pub make_dirs: Vec<PathBuf>,
}

fn quote(s: &str) -> String {
    shlex::try_quote(s)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| "''".into())
}

pub fn build_wrapper_args(cfg: &SandboxConfig, plan: &SandboxPlan) -> Vec<String> {
    let script = build_script(cfg, plan);
    vec![
        "/bin/sh".into(),
        "-c".into(),
        script,
        WRAPPER_NAME.into(),
    ]
}

pub fn build_script(cfg: &SandboxConfig, plan: &SandboxPlan) -> String {
    let mut script = String::new();
    if !plan.make_dirs.is_empty() {
        let dirs: Vec<String> = plan
            .make_dirs
            .iter()
            .map(|d| quote(&d.to_string_lossy()))
            .collect();
        script.push_str(&format!(
            "for d in {}; do mkdir -p -- \"$d\" || exit 126; done; ",
            dirs.join(" ")
        ));
    }
    script.push_str(SESSION);
    script.push_str(ROOT_LINKS);
    if !cfg.devices {
        script.push_str(DEVICES);
    }
    if cfg.network {
        script.push_str(RESOLVER);
    }

    let mut args = vec![
        quote(&plan.bwrap_path),
        "--unshare-user".into(),
        "--unshare-pid".into(),
        "--unshare-uts".into(),
        "--unshare-cgroup-try".into(),
        "--new-session".into(),
    ];
    if !cfg.network {
        args.push("--unshare-net".into());
    }
    args.extend([
        "--ro-bind".into(),
        "/usr".into(),
        "/usr".into(),
        "$o".into(),
        "--ro-bind".into(),
        "/etc".into(),
        "/etc".into(),
        "--ro-bind-try".into(),
        "/opt".into(),
        "/opt".into(),
        "--ro-bind".into(),
        "/sys".into(),
        "/sys".into(),
        "--proc".into(),
        "/proc".into(),
    ]);
    if cfg.devices {
        args.extend(["--dev-bind".into(), "/dev".into(), "/dev".into()]);
    } else {
        args.extend([
            "--dev".into(),
            "/dev".into(),
            "--dev-bind-try".into(),
            "/dev/dri".into(),
            "/dev/dri".into(),
            "$v".into(),
        ]);
    }
    args.extend([
        "--tmpfs".into(),
        "/tmp".into(),
        "--ro-bind-try".into(),
        "/tmp/.X11-unix".into(),
        "/tmp/.X11-unix".into(),
        "--tmpfs".into(),
        "/run".into(),
        "--ro-bind-try".into(),
        "/run/udev".into(),
        "/run/udev".into(),
        "--ro-bind-try".into(),
        "/run/opengl-driver".into(),
        "/run/opengl-driver".into(),
    ]);
    if cfg.network {
        args.push("$n".into());
    }
    args.extend([
        "--perms".into(),
        "0700".into(),
        "--dir".into(),
        "\"$r\"".into(),
        "--ro-bind-try".into(),
        "\"$w\"".into(),
        "\"$w\"".into(),
        "--ro-bind-try".into(),
        "\"$r/pipewire-0\"".into(),
        "\"$r/pipewire-0\"".into(),
        "--ro-bind-try".into(),
        "\"$r/pulse/native\"".into(),
        "\"$r/pulse/native\"".into(),
        "--setenv".into(),
        "XDG_RUNTIME_DIR".into(),
        "\"$r\"".into(),
    ]);

    let host_home = plan.host_home.to_string_lossy();
    let private_home = plan.private_home.to_string_lossy();
    if !host_home.is_empty() {
        args.extend(["--bind".into(), quote(&private_home), quote(&host_home)]);
    }
    args.extend(["--ro-bind-try".into(), "\"$x\"".into(), "\"$x\"".into()]);

    for bind in &plan.binds {
        let p = quote(&bind.path.to_string_lossy());
        let flag = match (bind.writable, bind.required) {
            (true, true) => "--bind",
            (true, false) => "--bind-try",
            (false, _) => "--ro-bind-try",
        };
        args.extend([flag.into(), p.clone(), p]);
    }

    if cfg.shared_folders {
        for extra in &cfg.extra_shared_paths {
            let trimmed = extra.trim();
            if !trimmed.is_empty() {
                let p = quote(trimmed);
                args.extend(["--bind-try".into(), p.clone(), p]);
            }
        }
    }

    for var in UNSET_VARS {
        args.extend(["--unsetenv".into(), var.into()]);
    }
    args.extend([
        "--setenv".into(),
        ENV_INSIDE.into(),
        "1".into(),
        "--".into(),
        "/bin/sh".into(),
        "-c".into(),
        quote(WAIT_ALL),
        "sh".into(),
        "\"$@\"".into(),
    ]);

    script.push_str("exec ");
    script.push_str(&args.join(" "));
    script
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bwrap_version_and_builds_isolated_script_with_exceptions() {
        assert_eq!(parse_bwrap_version("bubblewrap 0.11.0"), Some((0, 11, 0)));
        assert!(BwrapInfo { path: "/usr/bin/bwrap".into(), version: (0, 11, 0) }.supported());
        assert!(!BwrapInfo { path: "/usr/bin/bwrap".into(), version: (0, 4, 1) }.supported());

        let plan = SandboxPlan {
            bwrap_path: "/usr/bin/bwrap".into(),
            host_home: PathBuf::from("/home/player"),
            private_home: private_home_dir(Path::new("/data"), "epic:Game"),
            binds: vec![
                SandboxBind {
                    path: PathBuf::from("/games/My Game"),
                    writable: false,
                    required: false,
                },
                SandboxBind {
                    path: PathBuf::from("/data/prefixes/epic_Game"),
                    writable: true,
                    required: true,
                },
            ],
            make_dirs: vec![
                private_home_dir(Path::new("/data"), "epic:Game"),
                PathBuf::from("/data/prefixes/epic_Game"),
            ],
        };

        let strict = SandboxConfig {
            enabled: true,
            ..Default::default()
        };
        let strict_script = build_script(&strict, &plan);
        assert!(!strict_script.contains('\n'));
        assert!(strict_script.contains("--unshare-net"));
        assert!(strict_script.contains("--unshare-pid"));
        assert!(strict_script.contains("--ro-bind-try '/games/My Game' '/games/My Game'"));
        assert!(strict_script.contains("--bind /data/prefixes/epic_Game /data/prefixes/epic_Game"));
        assert!(strict_script.contains("--setenv RAESIR_SANDBOX 1"));

        let relaxed = SandboxConfig {
            enabled: true,
            network: true,
            game_folder: true,
            shared_folders: true,
            devices: true,
            extra_shared_paths: vec!["/mnt/mods".into()],
        };
        let relaxed_script = build_script(&relaxed, &plan);
        assert!(!relaxed_script.contains("--unshare-net"));
        assert!(relaxed_script.contains("--dev-bind /dev /dev"));
        assert!(relaxed_script.contains("--bind-try /mnt/mods /mnt/mods"));
    }
}
