pub mod anticheat;
pub mod dlls;
pub mod pe;

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

pub const FAST_EXIT_SECS: u64 = 10;
pub const RECOMMENDED_MAX_MAP_COUNT: u64 = 1_048_576;
pub const MIN_SAFE_MAX_MAP_COUNT: u64 = 524_288;
pub const WINEDEBUG_DIAGNOSTIC: &str = "-all,err+module";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    Proton,
    Wine,
    Native,
}

impl RunKind {
    pub fn is_windows(self) -> bool {
        self != Self::Native
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DiagnosticProblem {
    MissingDlls {
        dlls: Vec<String>,
        verbs: Vec<String>,
    },
    DotNetMissing,
    Dx12WithoutVkd3d,
    Direct3dWithoutDxvk,
    AntiCheat {
        names: Vec<String>,
        status: anticheat::AntiCheatStatus,
    },
    MaxMapCount {
        current: u64,
    },
    VulkanUnavailable,
    TooManyOpenFiles,
    WineserverMismatch,
    MissingSharedLibs {
        libs: Vec<String>,
        wrong_arch: bool,
    },
    ExecutableMissing,
    SandboxFailed,
    ReShadeConflict,
    Crash,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DiagnosticFix {
    InstallWinetricks { verbs: Vec<String> },
    UseProton,
    RaiseMaxMapCount,
    DisableEsync,
    KillWineserver,
    DisableSandbox,
    DisableReShade,
}

impl DiagnosticFix {
    pub fn label(&self) -> String {
        match self {
            Self::InstallWinetricks { verbs } => {
                format!("Install {} & retry", verbs.join(", "))
            }
            Self::UseProton => "Switch to Proton & retry".into(),
            Self::RaiseMaxMapCount => "Raise vm.max_map_count & retry".into(),
            Self::DisableEsync => "Disable esync & retry".into(),
            Self::KillWineserver => "Reset wineserver & retry".into(),
            Self::DisableSandbox => "Disable sandbox & retry".into(),
            Self::DisableReShade => "Disable ReShade & retry".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticFinding {
    pub problem: DiagnosticProblem,
    pub summary: String,
    pub detail: String,
    pub fix: Option<DiagnosticFix>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiagnosticReport {
    pub game_key: String,
    pub game_title: String,
    pub exit_code: Option<i32>,
    pub elapsed_ms: u64,
    pub log_path: Option<PathBuf>,
    pub log_excerpt: String,
    pub findings: Vec<DiagnosticFinding>,
}

impl DiagnosticReport {
    pub fn primary(&self) -> Option<&DiagnosticFinding> {
        self.findings
            .iter()
            .find(|f| f.fix.is_some())
            .or_else(|| self.findings.first())
    }
}

#[derive(Debug, Clone)]
pub struct DiagnosticInput {
    pub game_key: String,
    pub game_title: String,
    pub run_kind: RunKind,
    pub exit_code: Option<i32>,
    pub elapsed_ms: u64,
    pub log: String,
    pub log_path: Option<PathBuf>,
    pub pe_imports: Vec<String>,
    pub installed_winetricks: Vec<String>,
    pub prefix_has_dxvk: bool,
    pub prefix_has_vkd3d: bool,
    pub anticheat: Option<anticheat::AntiCheatMatch>,
    pub max_map_count: Option<u64>,
    pub sandbox_enabled: bool,
    pub reshade_enabled: bool,
}

pub fn read_max_map_count() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/sys/vm/max_map_count")
            .ok()?
            .trim()
            .parse::<u64>()
            .ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

pub fn read_installed_winetricks(prefix: &Path) -> Vec<String> {
    std::fs::read_to_string(prefix.join("winetricks.log"))
        .map(|text| {
            text.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_ascii_lowercase)
                .collect()
        })
        .unwrap_or_default()
}

pub fn prefix_has_dxvk(prefix: &Path) -> bool {
    let sys32 = prefix.join("drive_c/windows/system32");
    let markers = ["d3d11.dll", "dxgi.dll", "d3d9.dll"];
    markers.iter().any(|dll| {
        std::fs::read(sys32.join(dll))
            .ok()
            .is_some_and(|bytes| bytes.windows(4).any(|w| w == b"DXVK"))
    })
}

pub fn prefix_has_vkd3d(prefix: &Path) -> bool {
    let sys32 = prefix.join("drive_c/windows/system32");
    std::fs::read(sys32.join("d3d12.dll"))
        .ok()
        .is_some_and(|bytes| bytes.windows(5).any(|w| w == b"vkd3d" || w == b"VKD3D"))
}

pub fn parse_missing_dlls(log: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for raw in log.lines() {
        let lower = raw.to_ascii_lowercase();
        let Some(pos) = lower.find("import_dll") else {
            continue;
        };
        let rest = &raw[pos + "import_dll".len()..];
        let rest_lower = rest.to_ascii_lowercase();
        let Some(lib_pos) = rest_lower.find("library ") else {
            continue;
        };
        let after_lib = rest[lib_pos + "library ".len()..].trim_start();
        let dll = after_lib
            .split(|c: char| c.is_whitespace() || c == '(')
            .next()
            .unwrap_or("")
            .trim();
        if dll.is_empty() || !rest_lower.contains("not found") {
            continue;
        }
        if !found.iter().any(|(d, _)| d.eq_ignore_ascii_case(dll)) {
            found.push((dll.to_owned(), truncate_line(raw)));
        }
    }
    found
}

pub fn parse_missing_shared_libs(log: &str) -> (Vec<String>, bool, Vec<String>) {
    let mut libs = Vec::new();
    let mut wrong_arch = false;
    let mut matched = Vec::new();
    for raw in log.lines() {
        let Some(idx) = raw.find("error while loading shared libraries:") else {
            continue;
        };
        let after = raw[idx + "error while loading shared libraries:".len()..].trim();
        let Some((lib, reason)) = after.split_once(':') else {
            continue;
        };
        let lib = lib.trim();
        if lib.is_empty() {
            continue;
        }
        if reason.contains("wrong ELF class") {
            wrong_arch = true;
        }
        if !libs.iter().any(|existing: &String| existing == lib) {
            libs.push(lib.to_owned());
            matched.push(truncate_line(raw));
        }
    }
    (libs, wrong_arch, matched)
}

fn any_line(log: &str, patterns: &[&[&str]]) -> Option<String> {
    log.lines()
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            patterns
                .iter()
                .any(|terms| terms.iter().all(|term| lower.contains(term)))
        })
        .map(truncate_line)
}

fn truncate_line(line: &str) -> String {
    let trimmed = line.trim();
    if trimmed.len() <= 220 {
        trimmed.to_owned()
    } else {
        let end = trimmed
            .char_indices()
            .nth(220)
            .map(|(idx, _)| idx)
            .unwrap_or(trimmed.len());
        format!("{}…", &trimmed[..end])
    }
}

pub fn diagnose(input: &DiagnosticInput) -> DiagnosticReport {
    let mut findings = Vec::new();
    let log = input.log.as_str();

    if input.sandbox_enabled
        && let Some(line) = any_line(
            log,
            &[
                &["bwrap:"],
                &["setting up uid map"],
                &["creating new namespace failed"],
                &["operation not permitted", "bwrap"],
            ],
        )
    {
        findings.push(DiagnosticFinding {
            problem: DiagnosticProblem::SandboxFailed,
            summary: "Bubblewrap sandbox failed to start for this game.".into(),
            detail: line,
            fix: Some(DiagnosticFix::DisableSandbox),
        });
    }

    if let Some(ac) = &input.anticheat {
        let names_label = if ac.names.is_empty() {
            "Anti-cheat".to_owned()
        } else {
            ac.names.join(", ")
        };
        if input.reshade_enabled {
            findings.push(DiagnosticFinding {
                problem: DiagnosticProblem::ReShadeConflict,
                summary: format!(
                    "ReShade DLL injection may be blocked by {names_label}."
                ),
                detail: format!("{} ({})", names_label, ac.status.label()),
                fix: Some(DiagnosticFix::DisableReShade),
            });
        }
        if ac.status.blocks_linux() {
            findings.push(DiagnosticFinding {
                problem: DiagnosticProblem::AntiCheat {
                    names: ac.names.clone(),
                    status: ac.status,
                },
                summary: format!(
                    "{names_label} is {} ({}).",
                    ac.status.label().to_ascii_lowercase(),
                    ac.source
                ),
                detail: format!("AreWeAntiCheatYet reports {} for {}.", ac.status.label(), input.game_title),
                fix: None,
            });
        }
    }

    if input.run_kind.is_windows() {
        let mut missing_dlls = Vec::new();
        let mut verbs = Vec::new();
        let mut detail_lines = Vec::new();

        for (dll, line) in parse_missing_dlls(log) {
            if let Some(verb) = dlls::verb_for_dll(&dll)
                && !verbs.iter().any(|v: &String| v == verb)
            {
                verbs.push(verb.to_owned());
            }
            missing_dlls.push(dll);
            detail_lines.push(line);
        }

        for imported in &input.pe_imports {
            if let Some(verb) = dlls::verb_for_dll(imported)
                && !input
                    .installed_winetricks
                    .iter()
                    .any(|installed| installed.eq_ignore_ascii_case(verb))
                && !verbs.iter().any(|v| v == verb)
            {
                verbs.push(verb.to_owned());
                if !missing_dlls.iter().any(|d| d.eq_ignore_ascii_case(imported)) {
                    missing_dlls.push(imported.clone());
                }
            }
        }

        if !missing_dlls.is_empty() {
            let summary = if verbs.is_empty() {
                format!("Missing Windows DLLs: {}.", missing_dlls.join(", "))
            } else {
                format!(
                    "Missing runtime DLLs ({}) — install {}.",
                    missing_dlls.iter().take(3).cloned().collect::<Vec<_>>().join(", "),
                    verbs.join(", ")
                )
            };
            findings.push(DiagnosticFinding {
                problem: DiagnosticProblem::MissingDlls {
                    dlls: missing_dlls,
                    verbs: verbs.clone(),
                },
                summary,
                detail: detail_lines.join("\n"),
                fix: (!verbs.is_empty()).then_some(DiagnosticFix::InstallWinetricks { verbs }),
            });
        }

        if let Some(line) = any_line(
            log,
            &[
                &["wine mono is not installed"],
                &["err:mscoree:load_mono"],
                &["could not find wine mono"],
            ],
        ) {
            findings.push(DiagnosticFinding {
                problem: DiagnosticProblem::DotNetMissing,
                summary: "This game requires .NET / Wine Mono, which is missing from its prefix."
                    .into(),
                detail: line,
                fix: Some(DiagnosticFix::InstallWinetricks {
                    verbs: vec!["dotnet48".into()],
                }),
            });
        }

        if input.run_kind == RunKind::Wine {
            let needs_d3d12 = input
                .pe_imports
                .iter()
                .any(|dll| dll.starts_with("d3d12"))
                || any_line(log, &[&["err:d3d12"], &["err:vkd3d"], &["d3d12createdevice"]]).is_some();
            if needs_d3d12 && !input.prefix_has_vkd3d {
                findings.push(DiagnosticFinding {
                    problem: DiagnosticProblem::Dx12WithoutVkd3d,
                    summary: "DirectX 12 game running under plain Wine without VKD3D-Proton.".into(),
                    detail: "Switch to Proton (which includes VKD3D-Proton) for DirectX 12 support.".into(),
                    fix: Some(DiagnosticFix::UseProton),
                });
            }

            let d3d_fail = any_line(log, &[&["err:d3d:"], &["err:d3d_caps"], &["wined3d", "err:"]]);
            if let Some(line) = d3d_fail
                && !input.prefix_has_dxvk
            {
                findings.push(DiagnosticFinding {
                    problem: DiagnosticProblem::Direct3dWithoutDxvk,
                    summary: "DirectX 9-11 rendering failed under plain Wine without DXVK.".into(),
                    detail: line,
                    fix: Some(DiagnosticFix::UseProton),
                });
            }
        }

        if let Some(line) = any_line(
            log,
            &[
                &["wine client error", "version mismatch"],
                &["your wine client and server"],
            ],
        ) {
            findings.push(DiagnosticFinding {
                problem: DiagnosticProblem::WineserverMismatch,
                summary: "A wineserver from a different Wine/Proton version is still running on this prefix.".into(),
                detail: line,
                fix: Some(DiagnosticFix::KillWineserver),
            });
        }

        if let Some(line) = any_line(log, &[&["too many open files"]]) {
            findings.push(DiagnosticFinding {
                problem: DiagnosticProblem::TooManyOpenFiles,
                summary: "Wine hit the open file descriptor limit (esync).".into(),
                detail: line,
                fix: Some(DiagnosticFix::DisableEsync),
            });
        }

        if let Some(line) = any_line(log, &[&["wine: cannot find"], &["wine: failed to open"]]) {
            findings.push(DiagnosticFinding {
                problem: DiagnosticProblem::ExecutableMissing,
                summary: "Wine could not locate the game executable.".into(),
                detail: line,
                fix: None,
            });
        }
    }

    if let Some(line) = any_line(
        log,
        &[
            &["vkcreateinstance failed"],
            &["vk_error_incompatible_driver"],
            &["failed to create vulkan instance"],
            &["vkenumeratephysicaldevices failed"],
            &["libvulkan.so.1", "cannot open shared object file"],
        ],
    ) {
        findings.push(DiagnosticFinding {
            problem: DiagnosticProblem::VulkanUnavailable,
            summary: "Vulkan failed to initialize — check your GPU Vulkan drivers.".into(),
            detail: line,
            fix: None,
        });
    }

    let (missing_libs, wrong_arch, lib_lines) = parse_missing_shared_libs(log);
    if !missing_libs.is_empty() {
        findings.push(DiagnosticFinding {
            problem: DiagnosticProblem::MissingSharedLibs {
                libs: missing_libs.clone(),
                wrong_arch,
            },
            summary: if wrong_arch {
                format!(
                    "Missing 32-bit system libraries: {}.",
                    missing_libs.join(", ")
                )
            } else {
                format!("Missing system libraries: {}.", missing_libs.join(", "))
            },
            detail: lib_lines.join("\n"),
            fix: None,
        });
    }

    let log_mentions_map_count = any_line(log, &[&["max_map_count"]]).is_some();
    if let Some(current) = input.max_map_count
        && (current < MIN_SAFE_MAX_MAP_COUNT || (log_mentions_map_count && current < RECOMMENDED_MAX_MAP_COUNT))
    {
        findings.push(DiagnosticFinding {
            problem: DiagnosticProblem::MaxMapCount { current },
            summary: format!(
                "vm.max_map_count is {current} (many modern games need {RECOMMENDED_MAX_MAP_COUNT})."
            ),
            detail: format!(
                "Current /proc/sys/vm/max_map_count is {current}. Raising it to {RECOMMENDED_MAX_MAP_COUNT} prevents memory-mapping crashes."
            ),
            fix: Some(DiagnosticFix::RaiseMaxMapCount),
        });
    }

    if findings.is_empty()
        && let Some(line) = any_line(
            log,
            &[
                &["unhandled page fault"],
                &["unhandled exception"],
                &["unhandled illegal instruction"],
                &["unhandled stack overflow"],
                &["segmentation fault"],
            ],
        )
    {
        findings.push(DiagnosticFinding {
            problem: DiagnosticProblem::Crash,
            summary: "The game crashed shortly after launching.".into(),
            detail: line,
            fix: None,
        });
    }

    let log_excerpt = log
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(40)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join("\n");

    DiagnosticReport {
        game_key: input.game_key.clone(),
        game_title: input.game_title.clone(),
        exit_code: input.exit_code,
        elapsed_ms: input.elapsed_ms,
        log_path: input.log_path.clone(),
        log_excerpt,
        findings,
    }
}

pub fn max_map_count_sysctl_command() -> String {
    format!(
        "printf 'vm.max_map_count = {RECOMMENDED_MAX_MAP_COUNT}\\n' > /etc/sysctl.d/99-raesir-max-map-count.conf && sysctl -w vm.max_map_count={RECOMMENDED_MAX_MAP_COUNT}"
    )
}

pub fn apply_raise_max_map_count() -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        let pkexec = crate::discovery::program("pkexec")
            .ok_or("pkexec is required to raise vm.max_map_count")?;
        let script = max_map_count_sysctl_command();
        let output = Command::new(pkexec)
            .args(["/bin/sh", "-c", &script])
            .output()
            .map_err(|e| format!("Could not run pkexec: {e}"))?;
        if output.status.success() {
            Ok(format!("Raised vm.max_map_count to {RECOMMENDED_MAX_MAP_COUNT}"))
        } else {
            let err = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            Err(if err.is_empty() {
                format!("Failed to raise vm.max_map_count ({})", output.status)
            } else {
                err
            })
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err("vm.max_map_count only applies on Linux".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_input() -> DiagnosticInput {
        DiagnosticInput {
            game_key: "steam:42".into(),
            game_title: "Test Game".into(),
            run_kind: RunKind::Proton,
            exit_code: Some(1),
            elapsed_ms: 1400,
            log: String::new(),
            log_path: None,
            pe_imports: vec![],
            installed_winetricks: vec![],
            prefix_has_dxvk: true,
            prefix_has_vkd3d: true,
            anticheat: None,
            max_map_count: Some(RECOMMENDED_MAX_MAP_COUNT),
            sandbox_enabled: false,
            reshade_enabled: false,
        }
    }

    #[test]
    fn detects_missing_dll_from_winedebug_and_suggests_winetricks_fix() {
        let mut input = base_input();
        input.log = r#"0024:err:module:import_dll Library MSVCP140.dll (which is needed by L"C:\game\game.exe") not found
0024:err:module:import_dll Library d3dcompiler_47.dll (which is needed by L"C:\game\game.exe") not found"#.into();

        let report = diagnose(&input);
        let primary = report.primary().unwrap();
        assert_eq!(
            primary.fix,
            Some(DiagnosticFix::InstallWinetricks {
                verbs: vec!["vcrun2022".into(), "d3dcompiler_47".into()]
            })
        );
        assert!(primary.summary.contains("vcrun2022"));
    }

    #[test]
    fn detects_missing_winetricks_from_pe_imports_when_not_installed() {
        let mut input = base_input();
        input.pe_imports = vec!["kernel32.dll".into(), "xaudio2_7.dll".into()];
        let report = diagnose(&input);
        assert_eq!(
            report.primary().and_then(|f| f.fix.clone()),
            Some(DiagnosticFix::InstallWinetricks {
                verbs: vec!["xact".into()]
            })
        );

        input.installed_winetricks = vec!["xact".into()];
        let clean = diagnose(&input);
        assert!(clean.findings.is_empty());
    }

    #[test]
    fn detects_low_max_map_count_and_offers_fix() {
        let mut input = base_input();
        input.max_map_count = Some(65_530);
        let report = diagnose(&input);
        let primary = report.primary().unwrap();
        assert_eq!(
            primary.problem,
            DiagnosticProblem::MaxMapCount { current: 65_530 }
        );
        assert_eq!(primary.fix, Some(DiagnosticFix::RaiseMaxMapCount));
    }

    #[test]
    fn detects_dx12_without_vkd3d_and_dx9_without_dxvk_under_plain_wine() {
        let mut input = base_input();
        input.run_kind = RunKind::Wine;
        input.prefix_has_vkd3d = false;
        input.pe_imports = vec!["d3d12.dll".into()];
        let report = diagnose(&input);
        assert_eq!(
            report.primary().unwrap().problem,
            DiagnosticProblem::Dx12WithoutVkd3d
        );
        assert_eq!(report.primary().unwrap().fix, Some(DiagnosticFix::UseProton));

        let mut d3d9 = base_input();
        d3d9.run_kind = RunKind::Wine;
        d3d9.prefix_has_dxvk = false;
        d3d9.log = "0024:err:d3d:wined3d_adapter_gl_init Failed".into();
        let report2 = diagnose(&d3d9);
        assert_eq!(
            report2.primary().unwrap().problem,
            DiagnosticProblem::Direct3dWithoutDxvk
        );
    }

    #[test]
    fn detects_anticheat_and_reshade_conflict() {
        let mut input = base_input();
        input.reshade_enabled = true;
        input.anticheat = Some(anticheat::AntiCheatMatch {
            names: vec!["Easy Anti-Cheat".into()],
            status: anticheat::AntiCheatStatus::Denied,
            source: "AreWeAntiCheatYet",
        });
        let report = diagnose(&input);
        assert_eq!(
            report.primary().unwrap().fix,
            Some(DiagnosticFix::DisableReShade)
        );
        assert!(report.findings.iter().any(|f| matches!(
            f.problem,
            DiagnosticProblem::AntiCheat {
                status: anticheat::AntiCheatStatus::Denied,
                ..
            }
        )));
    }

    #[test]
    fn detects_esync_wineserver_sandbox_and_missing_shared_libs() {
        let mut input = base_input();
        input.sandbox_enabled = true;
        input.log = "bwrap: setting up uid map: Permission denied".into();
        assert_eq!(
            diagnose(&input).primary().unwrap().fix,
            Some(DiagnosticFix::DisableSandbox)
        );

        let mut esync = base_input();
        esync.log = "esync: Too many open files".into();
        assert_eq!(
            diagnose(&esync).primary().unwrap().fix,
            Some(DiagnosticFix::DisableEsync)
        );

        let mut server = base_input();
        server.log = "wine client error:0: version mismatch 700/750.".into();
        assert_eq!(
            diagnose(&server).primary().unwrap().fix,
            Some(DiagnosticFix::KillWineserver)
        );

        let mut libs = base_input();
        libs.run_kind = RunKind::Native;
        libs.log = "./game: error while loading shared libraries: libSDL2-2.0.so.0: wrong ELF class: ELFCLASS64".into();
        assert_eq!(
            diagnose(&libs).primary().unwrap().problem,
            DiagnosticProblem::MissingSharedLibs {
                libs: vec!["libSDL2-2.0.so.0".into()],
                wrong_arch: true,
            }
        );
    }
}
