use std::{
    path::Path,
    process::{Command, Stdio},
};

const ALLOWED_KARGS: [&str; 4] = [
    "lockdown=integrity",
    "sysctl.kernel.kexec_load_disabled=1",
    "iommu.passthrough=0",
    "intel_iommu=on",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bootloader {
    RpmOstree,
    Grubby,
    Kernelstub,
    GrubUpdate,
    Grub2Mkconfig { output: String },
    Manual,
}

impl Bootloader {
    pub fn label(&self) -> &'static str {
        match self {
            Self::RpmOstree => "Fedora Atomic (rpm-ostree)",
            Self::Grubby => "GRUB (grubby)",
            Self::Kernelstub => "systemd-boot (kernelstub)",
            Self::GrubUpdate => "GRUB (update-grub)",
            Self::Grub2Mkconfig { .. } => "GRUB (grub2-mkconfig)",
            Self::Manual => "Linux bootloader",
        }
    }

    pub fn supports_auto_apply(&self) -> bool {
        !matches!(self, Self::Manual)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckCategory {
    KernelFlag,
    Bios,
    KernelFeature,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckStatus {
    Missing,
    StagedRebootRequired,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BiosInstruction {
    pub path: Vec<&'static str>,
    pub value: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EacCheck {
    pub id: &'static str,
    pub title: &'static str,
    pub category: CheckCategory,
    pub status: CheckStatus,
    pub detail: String,
    pub bios_steps: Vec<BiosInstruction>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EacReport {
    pub ready: bool,
    pub system_summary: String,
    pub bootloader: Bootloader,
    pub checks: Vec<EacCheck>,
    pub missing_kargs: Vec<&'static str>,
    pub staged_kargs: Vec<&'static str>,
    pub apply_command_display: Option<String>,
    pub reboot_to_bios: bool,
    pub reboot_command_display: &'static str,
}

impl EacReport {
    pub fn needs_reboot(&self) -> bool {
        self.reboot_to_bios || !self.staged_kargs.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BoardVendor {
    Asus,
    Msi,
    Gigabyte,
    Asrock,
    Generic,
}

impl BoardVendor {
    fn detect(board_vendor: &str, sys_vendor: &str) -> Self {
        let combined = format!("{board_vendor} {sys_vendor}").to_ascii_lowercase();
        if combined.contains("asus") {
            Self::Asus
        } else if combined.contains("micro-star") || combined.contains("msi") {
            Self::Msi
        } else if combined.contains("gigabyte") {
            Self::Gigabyte
        } else if combined.contains("asrock") {
            Self::Asrock
        } else {
            Self::Generic
        }
    }

    fn secure_boot_steps(self) -> Vec<BiosInstruction> {
        let step = |path: &[&'static str], value: &'static str| BiosInstruction {
            path: path.to_vec(),
            value,
        };
        match self {
            Self::Asus => vec![
                step(&["Boot", "Secure Boot", "OS Type"], "Windows UEFI mode"),
                step(&["Boot", "Secure Boot", "Key Management"], "Standard"),
            ],
            Self::Msi => vec![
                step(
                    &["Settings", "Advanced", "Windows OS Configuration", "Secure Boot"],
                    "Enabled",
                ),
                step(&["Secure Boot Mode"], "Standard"),
            ],
            Self::Gigabyte => vec![
                step(&["Boot", "Secure Boot"], "Enabled"),
                step(&["Boot", "Secure Boot Mode"], "Standard"),
            ],
            Self::Asrock => vec![
                step(&["Security", "Secure Boot"], "Enabled"),
                step(&["Security", "Secure Boot Mode"], "Standard"),
            ],
            Self::Generic => vec![
                step(&["Secure Boot"], "Enabled (Windows UEFI)"),
                step(&["Secure Boot Mode"], "Standard"),
            ],
        }
    }

    fn tpm_steps(self) -> Vec<BiosInstruction> {
        let step = |path: &[&'static str], value: &'static str| BiosInstruction {
            path: path.to_vec(),
            value,
        };
        match self {
            Self::Asus => vec![step(
                &["Advanced", "AMD fTPM / PCH-FW", "Firmware TPM"],
                "Enabled",
            )],
            Self::Msi => vec![step(
                &["Settings", "Security", "Trusted Computing", "Security Device"],
                "Enabled",
            )],
            Self::Gigabyte => vec![step(
                &["Settings", "Miscellaneous", "AMD fTPM / Intel PTT"],
                "Enabled",
            )],
            Self::Asrock => vec![step(
                &["Security", "AMD fTPM / Intel PTT"],
                "Enabled",
            )],
            Self::Generic => vec![step(&["TPM 2.0 (AMD fTPM / Intel PTT)"], "Enabled")],
        }
    }

    fn iommu_steps(self) -> Vec<BiosInstruction> {
        let step = |path: &[&'static str], value: &'static str| BiosInstruction {
            path: path.to_vec(),
            value,
        };
        match self {
            Self::Asus => vec![step(
                &["Advanced", "AMD CBS / NBIO (or VT-d)", "IOMMU"],
                "Enabled",
            )],
            Self::Msi => vec![step(
                &["Settings", "CPU Features", "SVM Mode & IOMMU"],
                "Enabled",
            )],
            Self::Gigabyte => vec![step(
                &["Settings", "IO Ports", "IOMMU (or VT-d)"],
                "Enabled",
            )],
            Self::Asrock => vec![step(&["Advanced", "AMD CBS", "IOMMU"], "Enabled")],
            Self::Generic => vec![step(&["IOMMU (AMD-Vi / Intel VT-d)"], "Enabled")],
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct HostSnapshot {
    pub os_name: String,
    pub cmdline: String,
    pub staged_kargs: String,
    pub lockdown: String,
    pub lsm: String,
    pub kexec_disabled: Option<u8>,
    pub secure_boot: Option<bool>,
    pub setup_mode: Option<bool>,
    pub tpm_present: bool,
    pub tpm_sha256: bool,
    pub iommu_groups: usize,
    pub btf_present: bool,
    pub board_vendor: String,
    pub board_name: String,
    pub sys_vendor: String,
    pub bootloader: Option<Bootloader>,
}

pub fn is_eac_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("fortnite_linux_unavailable")
        || lower.contains("easy anti-cheat")
        || lower.contains("iommu.passthrough=0")
        || lower.contains("intel_iommu=on")
}

pub fn needs_prelaunch_check(store: &str, game_id: &str) -> bool {
    cfg!(target_os = "linux")
        && store == "epic_v2"
        && game_id.eq_ignore_ascii_case("Fortnite")
}

fn in_flatpak() -> bool {
    cfg!(target_os = "linux") && Path::new("/.flatpak-info").is_file()
}

pub(crate) fn host_command(program: &str) -> Command {
    if in_flatpak() {
        let helper = Path::new("/app/bin/host-command");
        if helper.is_file() {
            let mut cmd = Command::new(helper);
            cmd.arg(program);
            return cmd;
        }
        let mut cmd = Command::new("/usr/bin/flatpak-spawn");
        cmd.arg("--host").arg(program);
        return cmd;
    }
    Command::new(program)
}

fn has_token(cmdline: &str, token: &str) -> bool {
    cmdline.split_whitespace().any(|part| part == token)
}

fn format_apply_command(bootloader: &Bootloader, missing: &[&str]) -> Option<String> {
    if missing.is_empty() {
        return None;
    }
    Some(match bootloader {
        Bootloader::RpmOstree => {
            let flags = missing
                .iter()
                .map(|arg| format!("--append-if-missing={arg}"))
                .collect::<Vec<_>>()
                .join(" ");
            format!("sudo rpm-ostree kargs {flags}")
        }
        Bootloader::Grubby => {
            format!(
                "sudo grubby --update-kernel=ALL --args=\"{}\"",
                missing.join(" ")
            )
        }
        Bootloader::Kernelstub => {
            format!("sudo kernelstub -a \"{}\"", missing.join(" "))
        }
        Bootloader::GrubUpdate => {
            format!(
                "sudo sed -i -E 's|^(GRUB_CMDLINE_LINUX_DEFAULT=\"[^\"]*)\"|\\1 {}\"|' /etc/default/grub && sudo update-grub",
                missing.join(" ")
            )
        }
        Bootloader::Grub2Mkconfig { output } => {
            format!(
                "sudo sed -i -E 's|^(GRUB_CMDLINE_LINUX_DEFAULT=\"[^\"]*)\"|\\1 {}\"|' /etc/default/grub && sudo grub2-mkconfig -o {output}",
                missing.join(" ")
            )
        }
        Bootloader::Manual => {
            format!("# Add to your bootloader kernel cmdline:\n{}", missing.join(" "))
        }
    })
}

pub fn evaluate(snapshot: &HostSnapshot) -> EacReport {
    let bootloader = snapshot.bootloader.clone().unwrap_or(Bootloader::Manual);
    let vendor = BoardVendor::detect(&snapshot.board_vendor, &snapshot.sys_vendor);
    let mut checks = Vec::new();
    let mut missing_kargs = Vec::new();
    let mut staged_kargs = Vec::new();

    let mut check_karg = |id: &'static str,
                          title: &'static str,
                          token: &'static str,
                          runtime_ok: bool,
                          detail_missing: &str| {
        let in_cmdline = has_token(&snapshot.cmdline, token);
        if in_cmdline && runtime_ok {
            return;
        }
        let staged = !in_cmdline && has_token(&snapshot.staged_kargs, token);
        if staged {
            staged_kargs.push(token);
            checks.push(EacCheck {
                id,
                title,
                category: CheckCategory::KernelFlag,
                status: CheckStatus::StagedRebootRequired,
                detail: token.to_owned(),
                bios_steps: Vec::new(),
            });
        } else {
            if !in_cmdline {
                missing_kargs.push(token);
            }
            checks.push(EacCheck {
                id,
                title,
                category: CheckCategory::KernelFlag,
                status: CheckStatus::Missing,
                detail: detail_missing.to_owned(),
                bios_steps: Vec::new(),
            });
        }
    };

    let lsm_has = |name: &str| snapshot.lsm.split(',').any(|item| item.trim() == name);
    let lockdown_integrity = snapshot.lockdown.contains("[integrity]");
    check_karg(
        "lockdown",
        "Kernel lockdown (integrity)",
        "lockdown=integrity",
        lockdown_integrity && lsm_has("lockdown"),
        "lockdown=integrity",
    );
    check_karg(
        "kexec",
        "Disable kexec loading",
        "sysctl.kernel.kexec_load_disabled=1",
        snapshot.kexec_disabled == Some(1),
        "sysctl.kernel.kexec_load_disabled=1",
    );
    check_karg(
        "iommu-passthrough",
        "IOMMU strict DMA translation",
        "iommu.passthrough=0",
        true,
        "iommu.passthrough=0",
    );
    check_karg(
        "intel-iommu",
        "IOMMU boot parameter",
        "intel_iommu=on",
        true,
        "intel_iommu=on",
    );

    let mut reboot_to_bios = false;
    if snapshot.secure_boot != Some(true) || snapshot.setup_mode == Some(true) {
        reboot_to_bios = true;
        let detail = if snapshot.secure_boot != Some(true) {
            "Secure Boot is disabled."
        } else {
            "Secure Boot is still in Setup Mode (factory keys not active)."
        };
        checks.push(EacCheck {
            id: "secure-boot",
            title: "UEFI Secure Boot",
            category: CheckCategory::Bios,
            status: CheckStatus::Missing,
            detail: detail.into(),
            bios_steps: vendor.secure_boot_steps(),
        });
    }
    if !snapshot.tpm_present || !snapshot.tpm_sha256 {
        reboot_to_bios = true;
        let detail = if !snapshot.tpm_present {
            "No TPM 2.0 device detected."
        } else {
            "TPM 2.0 SHA-256 PCR bank is unavailable."
        };
        checks.push(EacCheck {
            id: "tpm",
            title: "TPM 2.0",
            category: CheckCategory::Bios,
            status: CheckStatus::Missing,
            detail: detail.into(),
            bios_steps: vendor.tpm_steps(),
        });
    }
    if snapshot.iommu_groups == 0 {
        reboot_to_bios = true;
        checks.push(EacCheck {
            id: "iommu-hw",
            title: "Hardware IOMMU (AMD-Vi / Intel VT-d)",
            category: CheckCategory::Bios,
            status: CheckStatus::Missing,
            detail: "No active IOMMU groups found.".into(),
            bios_steps: vendor.iommu_steps(),
        });
    }

    if !lsm_has("bpf") {
        checks.push(EacCheck {
            id: "bpf-lsm",
            title: "BPF LSM kernel support",
            category: CheckCategory::KernelFeature,
            status: CheckStatus::Missing,
            detail: "Kernel does not expose bpf in /sys/kernel/security/lsm.".into(),
            bios_steps: Vec::new(),
        });
    }
    if !snapshot.btf_present {
        checks.push(EacCheck {
            id: "btf",
            title: "Kernel BTF metadata",
            category: CheckCategory::KernelFeature,
            status: CheckStatus::Missing,
            detail: "/sys/kernel/btf/vmlinux is missing in this kernel build.".into(),
            bios_steps: Vec::new(),
        });
    }

    let board = [snapshot.sys_vendor.trim(), snapshot.board_name.trim()]
        .into_iter()
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("System Product Name"))
        .collect::<Vec<_>>()
        .join(" ");
    let os_label = if snapshot.os_name.trim().is_empty() {
        bootloader.label()
    } else {
        snapshot.os_name.trim()
    };
    let system_summary = if board.is_empty() {
        os_label.to_owned()
    } else {
        format!("{os_label} · {board}")
    };
    let apply_command_display = format_apply_command(&bootloader, &missing_kargs);
    let reboot_command_display = if reboot_to_bios {
        "systemctl reboot --firmware-setup"
    } else {
        "systemctl reboot"
    };
    let ready = checks.is_empty();

    EacReport {
        ready,
        system_summary,
        bootloader,
        checks,
        missing_kargs,
        staged_kargs,
        apply_command_display,
        reboot_to_bios,
        reboot_command_display,
    }
}

fn parse_probe_output(output: &str) -> HostSnapshot {
    let mut snap = HostSnapshot::default();
    for line in output.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim();
        match key {
            "OS_NAME" => snap.os_name = value.trim_matches('"').to_owned(),
            "CMDLINE" => snap.cmdline = value.to_owned(),
            "STAGED" => snap.staged_kargs = value.to_owned(),
            "LOCKDOWN" => snap.lockdown = value.to_owned(),
            "LSM" => snap.lsm = value.to_owned(),
            "KEXEC" => snap.kexec_disabled = value.parse().ok(),
            "SECURE_BOOT" => snap.secure_boot = match value {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            },
            "SETUP_MODE" => snap.setup_mode = match value {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            },
            "TPM_PRESENT" => snap.tpm_present = value == "1",
            "TPM_SHA256" => snap.tpm_sha256 = value == "1",
            "IOMMU_GROUPS" => snap.iommu_groups = value.parse().unwrap_or(0),
            "BTF" => snap.btf_present = value == "1",
            "BOARD_VENDOR" => snap.board_vendor = value.to_owned(),
            "BOARD_NAME" => snap.board_name = value.to_owned(),
            "SYS_VENDOR" => snap.sys_vendor = value.to_owned(),
            "BOOTLOADER" => {
                snap.bootloader = Some(if value == "rpm-ostree" {
                    Bootloader::RpmOstree
                } else if value == "grubby" {
                    Bootloader::Grubby
                } else if value == "kernelstub" {
                    Bootloader::Kernelstub
                } else if value == "update-grub" {
                    Bootloader::GrubUpdate
                } else if let Some(out) = value.strip_prefix("grub2-mkconfig:") {
                    Bootloader::Grub2Mkconfig {
                        output: out.to_owned(),
                    }
                } else {
                    Bootloader::Manual
                });
            }
            _ => {}
        }
    }
    snap
}

#[cfg(target_os = "linux")]
pub fn probe() -> Result<EacReport, String> {
    if let Some(fixture) = std::env::var_os("RAESIR_EAC_FIXTURE") {
        let text = std::fs::read_to_string(&fixture)
            .map_err(|err| format!("Could not read EAC fixture: {err}"))?;
        return Ok(evaluate(&parse_probe_output(&text)));
    }
    let script = r#"
read_one() { [ -r "$1" ] && tr '\n' ' ' < "$1" | sed 's/  */ /g; s/^ //; s/ $//' || true; }
efi_byte() {
  if [ -r "$1" ]; then
    od -An -tu1 -j4 -N1 "$1" 2>/dev/null | tr -d ' \n'
  fi
}
printf 'OS_NAME=%s\n' "$(grep -m1 '^PRETTY_NAME=' /etc/os-release 2>/dev/null | cut -d= -f2- | tr -d '"')"
printf 'CMDLINE=%s\n' "$(read_one /proc/cmdline)"
printf 'LOCKDOWN=%s\n' "$(read_one /sys/kernel/security/lockdown)"
printf 'LSM=%s\n' "$(read_one /sys/kernel/security/lsm)"
printf 'KEXEC=%s\n' "$(read_one /proc/sys/kernel/kexec_load_disabled)"
printf 'SECURE_BOOT=%s\n' "$(efi_byte /sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c)"
printf 'SETUP_MODE=%s\n' "$(efi_byte /sys/firmware/efi/efivars/SetupMode-8be4df61-93ca-11d2-aa0d-00e098032b8c)"
if [ -d /sys/class/tpm ] && ls /sys/class/tpm/tpm* >/dev/null 2>&1; then
  printf 'TPM_PRESENT=1\n'
else
  printf 'TPM_PRESENT=0\n'
fi
if ls /sys/class/tpm/tpm*/pcr-sha256/0 >/dev/null 2>&1; then
  printf 'TPM_SHA256=1\n'
else
  printf 'TPM_SHA256=0\n'
fi
if [ -d /sys/kernel/iommu_groups ]; then
  printf 'IOMMU_GROUPS=%s\n' "$(ls -1 /sys/kernel/iommu_groups 2>/dev/null | wc -l | tr -d ' ')"
else
  printf 'IOMMU_GROUPS=0\n'
fi
[ -e /sys/kernel/btf/vmlinux ] && printf 'BTF=1\n' || printf 'BTF=0\n'
printf 'BOARD_VENDOR=%s\n' "$(read_one /sys/class/dmi/id/board_vendor)"
printf 'BOARD_NAME=%s\n' "$(read_one /sys/class/dmi/id/board_name)"
printf 'SYS_VENDOR=%s\n' "$(read_one /sys/class/dmi/id/sys_vendor)"
if [ -e /run/ostree-booted ] && command -v rpm-ostree >/dev/null 2>&1; then
  printf 'BOOTLOADER=rpm-ostree\n'
  printf 'STAGED=%s\n' "$(rpm-ostree kargs 2>/dev/null | tr '\n' ' ')"
elif command -v grubby >/dev/null 2>&1; then
  printf 'BOOTLOADER=grubby\n'
elif command -v kernelstub >/dev/null 2>&1; then
  printf 'BOOTLOADER=kernelstub\n'
elif [ -f /etc/default/grub ] && command -v update-grub >/dev/null 2>&1; then
  printf 'BOOTLOADER=update-grub\n'
elif [ -f /etc/default/grub ] && command -v grub2-mkconfig >/dev/null 2>&1; then
  if [ -f /boot/grub2/grub.cfg ]; then
    printf 'BOOTLOADER=grub2-mkconfig:/boot/grub2/grub.cfg\n'
  elif [ -f /boot/grub/grub.cfg ]; then
    printf 'BOOTLOADER=grub2-mkconfig:/boot/grub/grub.cfg\n'
  else
    printf 'BOOTLOADER=manual\n'
  fi
else
  printf 'BOOTLOADER=manual\n'
fi
"#;
    let output = host_command("sh")
        .arg("-c")
        .arg(script)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("Could not inspect host EAC settings: {err}"))?;
    if !output.status.success() {
        return Err("Host security inspection failed.".into());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(evaluate(&parse_probe_output(&text)))
}

#[cfg(not(target_os = "linux"))]
pub fn probe() -> Result<EacReport, String> {
    Err("Linux EAC checks are only available on Linux.".into())
}

fn validate_kargs(kargs: &[&str]) -> Result<Vec<&'static str>, String> {
    let mut validated = Vec::with_capacity(kargs.len());
    for &arg in kargs {
        let Some(&known) = ALLOWED_KARGS.iter().find(|&&allowed| allowed == arg) else {
            return Err(format!("Unsupported kernel parameter: {arg}"));
        };
        if !validated.contains(&known) {
            validated.push(known);
        }
    }
    Ok(validated)
}

#[cfg(target_os = "linux")]
pub fn apply_kernel_args(report: &EacReport) -> Result<String, String> {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return Err("System actions are disabled in this diagnostic profile.".into());
    }
    let kargs = validate_kargs(&report.missing_kargs)?;
    if kargs.is_empty() {
        return Ok("All required kernel flags are already configured.".into());
    }
    let mut cmd = host_command("pkexec");
    match &report.bootloader {
        Bootloader::RpmOstree => {
            cmd.arg("rpm-ostree").arg("kargs");
            for arg in &kargs {
                cmd.arg(format!("--append-if-missing={arg}"));
            }
        }
        Bootloader::Grubby => {
            cmd.arg("grubby")
                .arg("--update-kernel=ALL")
                .arg(format!("--args={}", kargs.join(" ")));
        }
        Bootloader::Kernelstub => {
            cmd.arg("kernelstub").arg("-a").arg(kargs.join(" "));
        }
        Bootloader::GrubUpdate => {
            let joined = kargs.join(" ");
            let script = format!(
                r#"set -e
file=/etc/default/grub
for flag in {joined}; do
  grep -Eq "(^|[[:space:]\"'])$flag([[:space:]\"']|$)" "$file" || \
    sed -i -E "s|^(GRUB_CMDLINE_LINUX_DEFAULT=\"[^\"]*)\"|\1 $flag\"|" "$file"
done
update-grub"#
            );
            cmd.arg("sh").arg("-c").arg(script);
        }
        Bootloader::Grub2Mkconfig { output } => {
            let joined = kargs.join(" ");
            let script = format!(
                r#"set -e
file=/etc/default/grub
for flag in {joined}; do
  grep -Eq "(^|[[:space:]\"'])$flag([[:space:]\"']|$)" "$file" || \
    sed -i -E "s|^(GRUB_CMDLINE_LINUX_DEFAULT=\"[^\"]*)\"|\1 $flag\"|" "$file"
done
grub2-mkconfig -o "$1""#
            );
            cmd.arg("sh").arg("-c").arg(script).arg("raesir-grub").arg(output);
        }
        Bootloader::Manual => {
            return Err(
                "Could not detect an automated bootloader tool. Copy the kernel flags into your bootloader configuration manually."
                    .into(),
            );
        }
    }
    let output = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("Could not run host command via pkexec: {err}"))?;
    if output.status.success() {
        return Ok("Kernel flags applied. Reboot to activate them.".into());
    }
    if matches!(output.status.code(), Some(126 | 127)) {
        return Err("Administrator authentication was cancelled.".into());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let detail = if !stderr.is_empty() { stderr } else { stdout };
    if detail.is_empty() {
        Err("Failed to update kernel boot parameters on host.".into())
    } else {
        Err(format!("Failed to update kernel boot parameters: {detail}"))
    }
}

#[cfg(not(target_os = "linux"))]
pub fn apply_kernel_args(_report: &EacReport) -> Result<String, String> {
    Err("Linux kernel configuration is only available on Linux.".into())
}

#[cfg(target_os = "linux")]
pub fn reboot_host(to_bios: bool) -> Result<(), String> {
    if std::env::var_os("RAESIR_DISABLE_ACTIONS").is_some() {
        return Err("System actions are disabled in this diagnostic profile.".into());
    }
    let mut cmd = host_command("systemctl");
    cmd.arg("reboot");
    if to_bios {
        cmd.arg("--firmware-setup");
    }
    let output = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("Could not invoke host reboot: {err}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if stderr.is_empty() {
        Err("Could not reboot the host system.".into())
    } else {
        Err(format!("Could not reboot the host system: {stderr}"))
    }
}

#[cfg(not(target_os = "linux"))]
pub fn reboot_host(_to_bios: bool) -> Result<(), String> {
    Err("Host reboot is only available on Linux.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passing_snapshot() -> HostSnapshot {
        HostSnapshot {
            os_name: String::new(),
            cmdline: "rhgb quiet sysctl.kernel.kexec_load_disabled=1 iommu.passthrough=0 intel_iommu=on lockdown=integrity".into(),
            staged_kargs: String::new(),
            lockdown: "none [integrity] confidentiality".into(),
            lsm: "lockdown,capability,yama,selinux,bpf,landlock".into(),
            kexec_disabled: Some(1),
            secure_boot: Some(true),
            setup_mode: Some(false),
            tpm_present: true,
            tpm_sha256: true,
            iommu_groups: 32,
            btf_present: true,
            board_vendor: "ASUSTeK COMPUTER INC.".into(),
            board_name: "TUF GAMING B650-PLUS".into(),
            sys_vendor: "ASUS".into(),
            bootloader: Some(Bootloader::RpmOstree),
        }
    }

    #[test]
    fn passing_machine_reports_ready() {
        let report = evaluate(&passing_snapshot());
        assert!(report.ready);
        assert!(report.checks.is_empty());
        assert!(report.missing_kargs.is_empty());
        assert!(report.apply_command_display.is_none());
        assert!(!report.reboot_to_bios);
        assert_eq!(
            report.system_summary,
            "Fedora Atomic (rpm-ostree) · ASUS TUF GAMING B650-PLUS"
        );
    }

    #[test]
    fn missing_kargs_and_asus_bios_produce_exact_commands_and_hints() {
        let mut snap = passing_snapshot();
        snap.cmdline = "rhgb quiet".into();
        snap.lockdown = "[none] integrity confidentiality".into();
        snap.kexec_disabled = Some(0);
        snap.secure_boot = Some(false);
        snap.iommu_groups = 0;

        let report = evaluate(&snap);
        assert!(!report.ready);
        assert!(report.reboot_to_bios);
        assert_eq!(report.reboot_command_display, "systemctl reboot --firmware-setup");
        assert_eq!(
            report.missing_kargs,
            vec![
                "lockdown=integrity",
                "sysctl.kernel.kexec_load_disabled=1",
                "iommu.passthrough=0",
                "intel_iommu=on",
            ]
        );
        assert_eq!(
            report.apply_command_display.as_deref(),
            Some(
                "sudo rpm-ostree kargs --append-if-missing=lockdown=integrity --append-if-missing=sysctl.kernel.kexec_load_disabled=1 --append-if-missing=iommu.passthrough=0 --append-if-missing=intel_iommu=on"
            )
        );
        let sb = report.checks.iter().find(|c| c.id == "secure-boot").unwrap();
        assert!(sb.bios_steps.iter().any(|s| s.value == "Windows UEFI mode"));
        assert!(sb.bios_steps.iter().any(|s| s.value == "Standard"));
    }

    #[test]
    fn staged_rpm_ostree_kargs_mark_reboot_required_without_reapplying() {
        let mut snap = passing_snapshot();
        snap.cmdline = "rhgb quiet sysctl.kernel.kexec_load_disabled=1 iommu.passthrough=0 lockdown=integrity".into();
        snap.staged_kargs = "rhgb quiet sysctl.kernel.kexec_load_disabled=1 iommu.passthrough=0 lockdown=integrity intel_iommu=on".into();

        let report = evaluate(&snap);
        assert!(!report.ready);
        assert!(report.missing_kargs.is_empty());
        assert_eq!(report.staged_kargs, vec!["intel_iommu=on"]);
        assert!(report.apply_command_display.is_none());
        assert!(!report.reboot_to_bios);
        assert!(report.needs_reboot());
        assert_eq!(report.reboot_command_display, "systemctl reboot");
        assert_eq!(report.checks[0].status, CheckStatus::StagedRebootRequired);
    }

    #[test]
    fn formats_commands_for_grubby_kernelstub_and_grub() {
        let mut snap = passing_snapshot();
        snap.cmdline = "rhgb quiet sysctl.kernel.kexec_load_disabled=1 iommu.passthrough=0 lockdown=integrity".into();

        snap.bootloader = Some(Bootloader::Grubby);
        assert_eq!(
            evaluate(&snap).apply_command_display.as_deref(),
            Some("sudo grubby --update-kernel=ALL --args=\"intel_iommu=on\"")
        );

        snap.bootloader = Some(Bootloader::Kernelstub);
        assert_eq!(
            evaluate(&snap).apply_command_display.as_deref(),
            Some("sudo kernelstub -a \"intel_iommu=on\"")
        );

        snap.bootloader = Some(Bootloader::GrubUpdate);
        assert!(
            evaluate(&snap)
                .apply_command_display
                .unwrap()
                .contains("update-grub")
        );
    }

    #[test]
    fn parses_probe_output_and_validates_karg_allowlist() {
        let raw = "\
CMDLINE=rhgb quiet iommu.passthrough=0
STAGED=rhgb quiet iommu.passthrough=0 intel_iommu=on
LOCKDOWN=none [integrity] confidentiality
LSM=lockdown,bpf
KEXEC=1
SECURE_BOOT=1
SETUP_MODE=0
TPM_PRESENT=1
TPM_SHA256=1
IOMMU_GROUPS=32
BTF=1
BOARD_VENDOR=ASUSTeK COMPUTER INC.
BOARD_NAME=TUF GAMING B650-PLUS
SYS_VENDOR=ASUS
BOOTLOADER=rpm-ostree
";
        let snap = parse_probe_output(raw);
        assert_eq!(snap.secure_boot, Some(true));
        assert_eq!(snap.setup_mode, Some(false));
        assert_eq!(snap.iommu_groups, 32);
        assert_eq!(snap.bootloader, Some(Bootloader::RpmOstree));

        assert!(validate_kargs(&["intel_iommu=on", "lockdown=integrity"]).is_ok());
        assert!(validate_kargs(&["intel_iommu=on; rm -rf /"]).is_err());
    }
}
