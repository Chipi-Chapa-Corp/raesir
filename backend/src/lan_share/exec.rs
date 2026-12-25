use crate::platform;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::Mutex,
    time::Instant,
};

const MAX_OUTPUT_BYTES: usize = 512 * 1024;
const MAX_JOBS: usize = 40;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecMode {
    #[default]
    ManualApprove,
    ApproveRoot,
    UserspaceOnly,
    AutoApprove,
}

impl ExecMode {
    pub const ALL: [Self; 4] = [
        Self::ManualApprove,
        Self::ApproveRoot,
        Self::UserspaceOnly,
        Self::AutoApprove,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::ManualApprove => "manual_approve",
            Self::ApproveRoot => "approve_root",
            Self::UserspaceOnly => "userspace_only",
            Self::AutoApprove => "auto_approve",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ManualApprove => "Manual Approve",
            Self::ApproveRoot => "Approve Root",
            Self::UserspaceOnly => "Userspace Only",
            Self::AutoApprove => "Auto Approve",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::ManualApprove => "Ask on this device before running any command",
            Self::ApproveRoot => "Run normal commands automatically; ask before root",
            Self::UserspaceOnly => "Run normal commands automatically; block all root",
            Self::AutoApprove => "Run all commands (including root) without asking",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|&m| m == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandState {
    PendingApproval,
    Running,
    Completed,
    Denied,
    Blocked,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Command,
    SshKey,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CommandJob {
    pub id: String,
    pub kind: JobKind,
    pub command: String,
    pub as_root: bool,
    pub state: CommandState,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub error: Option<String>,
    pub created_at: String,
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SshStatus {
    pub user: String,
    pub sshd_active: bool,
    pub authorized_keys: usize,
    pub supported: bool,
}

pub(super) struct JobStore {
    jobs: Vec<CommandJob>,
    pending_passwords: HashMap<String, String>,
}

impl Default for JobStore {
    fn default() -> Self {
        Self {
            jobs: Vec::new(),
            pending_passwords: HashMap::new(),
        }
    }
}

impl JobStore {
    pub(super) fn push(&mut self, job: CommandJob, sudo_password: Option<String>) {
        if let Some(pw) = sudo_password.filter(|s| !s.is_empty()) {
            self.pending_passwords.insert(job.id.clone(), pw);
        }
        self.jobs.insert(0, job);
        while self.jobs.len() > MAX_JOBS {
            if let Some(old) = self.jobs.pop() {
                self.pending_passwords.remove(&old.id);
            }
        }
    }

    pub(super) fn get(&self, id: &str) -> Option<CommandJob> {
        self.jobs.iter().find(|j| j.id == id).cloned()
    }

    pub(super) fn pending(&self) -> Vec<CommandJob> {
        self.jobs
            .iter()
            .rev()
            .filter(|j| j.state == CommandState::PendingApproval)
            .cloned()
            .collect()
    }

    pub(super) fn recent(&self) -> Vec<CommandJob> {
        self.jobs.iter().take(12).cloned().collect()
    }

    pub(super) fn take_for_approval(&mut self, id: &str) -> Option<(CommandJob, Option<String>)> {
        let job = self.jobs.iter_mut().find(|j| j.id == id)?;
        if job.state != CommandState::PendingApproval {
            return None;
        }
        job.state = CommandState::Running;
        let pw = self.pending_passwords.remove(id);
        Some((job.clone(), pw))
    }

    pub(super) fn deny(&mut self, id: &str) -> Option<CommandJob> {
        self.pending_passwords.remove(id);
        let job = self.jobs.iter_mut().find(|j| j.id == id)?;
        if job.state != CommandState::PendingApproval {
            return None;
        }
        job.state = CommandState::Denied;
        job.error = Some("Denied on device".into());
        Some(job.clone())
    }

    pub(super) fn finish(
        &mut self,
        id: &str,
        exit_code: Option<i32>,
        stdout: String,
        stderr: String,
        error: Option<String>,
        duration_ms: u64,
    ) {
        self.pending_passwords.remove(id);
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            job.exit_code = exit_code;
            job.stdout = stdout;
            job.stderr = stderr;
            job.duration_ms = Some(duration_ms);
            job.error = error.clone();
            job.state = if error.is_some() {
                CommandState::Failed
            } else {
                CommandState::Completed
            };
        }
    }

    pub(super) fn clear_secrets(&mut self) {
        self.pending_passwords.clear();
    }
}

pub fn generate_session_pin() -> String {
    let bytes = *uuid::Uuid::new_v4().as_bytes();
    let num = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    format!("{:06}", num % 1_000_000)
}

pub fn detect_root_intent(command: &str) -> bool {
    for segment in command.split([';', '|', '&', '\n']) {
        let mut tokens = segment.split_whitespace();
        while let Some(tok) = tokens.next() {
            if tok.contains('=') && !tok.starts_with('-') && !tok.starts_with('/') {
                continue;
            }
            let base = tok.rsplit('/').next().unwrap_or(tok);
            if matches!(base, "sudo" | "pkexec" | "doas" | "su" | "run0") {
                return true;
            }
            break;
        }
    }
    false
}

pub fn should_auto_run(mode: ExecMode, is_root: bool) -> Result<bool, &'static str> {
    match (mode, is_root) {
        (ExecMode::AutoApprove, _) => Ok(true),
        (ExecMode::ApproveRoot, false) => Ok(true),
        (ExecMode::ApproveRoot, true) => Ok(false),
        (ExecMode::UserspaceOnly, false) => Ok(true),
        (ExecMode::UserspaceOnly, true) => Err("Root commands are blocked in Userspace Only mode"),
        (ExecMode::ManualApprove, _) => Ok(false),
    }
}

pub(super) fn run_job_sync(
    jobs: &Mutex<JobStore>,
    job: CommandJob,
    sudo_password: Option<String>,
    cwd: &Path,
) {
    let started = Instant::now();
    let (exit_code, stdout, stderr, error) =
        execute_host_command(&job.command, job.as_root, sudo_password.as_deref(), cwd);
    let elapsed = started.elapsed().as_millis() as u64;
    let mut guard = jobs.lock().unwrap_or_else(|e| e.into_inner());
    guard.finish(&job.id, exit_code, stdout, stderr, error, elapsed);
}

pub fn execute_host_command(
    command: &str,
    as_root: bool,
    sudo_password: Option<&str>,
    cwd: &Path,
) -> (Option<i32>, String, String, Option<String>) {
    #[cfg(unix)]
    {
        let in_flatpak = Path::new("/.flatpak-info").exists();
        let make_base = |program: &str, args: &[&str]| -> Command {
            if in_flatpak {
                let mut cmd = Command::new("flatpak-spawn");
                cmd.arg("--host").arg(program).args(args);
                cmd
            } else {
                let mut cmd = Command::new(program);
                cmd.args(args);
                cmd
            }
        };

        let mut cmd = if as_root {
            if sudo_password.is_some_and(|p| !p.is_empty()) {
                make_base("sudo", &["-S", "-p", "", "sh", "-lc", command])
            } else {
                make_base("sudo", &["-n", "sh", "-lc", command])
            }
        } else {
            make_base("sh", &["-lc", command])
        };

        if cwd.is_dir() {
            cmd.current_dir(cwd);
        }
        cmd.stdin(if as_root && sudo_password.is_some_and(|p| !p.is_empty()) {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(err) => {
                return (
                    None,
                    String::new(),
                    String::new(),
                    Some(format!("Failed to start command: {err}")),
                );
            }
        };

        if as_root
            && let Some(pw) = sudo_password.filter(|p| !p.is_empty())
            && let Some(mut stdin) = child.stdin.take()
        {
            let _ = stdin.write_all(pw.as_bytes());
            let _ = stdin.write_all(b"\n");
            let _ = stdin.flush();
        }

        match child.wait_with_output() {
            Ok(out) => {
                let stdout = truncate_utf8(&out.stdout, MAX_OUTPUT_BYTES);
                let mut stderr = truncate_utf8(&out.stderr, MAX_OUTPUT_BYTES);
                let code = out.status.code();
                if as_root
                    && code != Some(0)
                    && sudo_password.is_none_or(|p| p.is_empty())
                    && (stderr.contains("a password is required")
                        || stderr.contains("no tty present"))
                {
                    stderr.push_str(
                        "\nHint: enter your sudo password in the Root Password box (on Steam Deck set one once with `passwd`).",
                    );
                }
                (code, stdout, stderr, None)
            }
            Err(err) => (
                None,
                String::new(),
                String::new(),
                Some(format!("Command failed: {err}")),
            ),
        }
    }

    #[cfg(windows)]
    {
        if as_root {
            return (
                None,
                String::new(),
                String::new(),
                Some("Root elevation is only supported on Linux/SteamOS".into()),
            );
        }
        let mut cmd = Command::new("cmd");
        cmd.args(["/C", command]);
        if cwd.is_dir() {
            cmd.current_dir(cwd);
        }
        match cmd.output() {
            Ok(out) => (
                out.status.code(),
                truncate_utf8(&out.stdout, MAX_OUTPUT_BYTES),
                truncate_utf8(&out.stderr, MAX_OUTPUT_BYTES),
                None,
            ),
            Err(err) => (
                None,
                String::new(),
                String::new(),
                Some(format!("Failed to start command: {err}")),
            ),
        }
    }
}

fn truncate_utf8(bytes: &[u8], max: usize) -> String {
    if bytes.len() <= max {
        String::from_utf8_lossy(bytes).into_owned()
    } else {
        let mut out = String::from_utf8_lossy(&bytes[..max]).into_owned();
        out.push_str("\n… [output truncated]");
        out
    }
}

pub fn current_username() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            platform::home()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .filter(|s| !s.trim().is_empty())
        })
        .unwrap_or_else(|| "deck".to_owned())
}

pub fn read_ssh_status() -> SshStatus {
    let user = current_username();
    let home = platform::home();
    let authorized_keys = home
        .as_deref()
        .map(count_authorized_keys)
        .unwrap_or(0);

    #[cfg(target_os = "linux")]
    let (supported, sshd_active) = {
        let in_flatpak = Path::new("/.flatpak-info").exists();
        let active = ["sshd", "ssh"].iter().any(|svc| {
            let mut cmd = if in_flatpak {
                let mut c = Command::new("flatpak-spawn");
                c.args(["--host", "systemctl", "is-active", "--quiet", svc]);
                c
            } else {
                let mut c = Command::new("systemctl");
                c.args(["is-active", "--quiet", svc]);
                c
            };
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        });
        (true, active)
    };

    #[cfg(not(target_os = "linux"))]
    let (supported, sshd_active) = (false, false);

    SshStatus {
        user,
        sshd_active,
        authorized_keys,
        supported,
    }
}

fn count_authorized_keys(home: &Path) -> usize {
    let path = home.join(".ssh").join("authorized_keys");
    fs::read_to_string(path)
        .map(|text| {
            text.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .count()
        })
        .unwrap_or(0)
}

pub fn validate_ssh_public_key(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("SSH public key cannot be empty".into());
    }
    if trimmed.contains('\n') || trimmed.contains('\r') || trimmed.contains('\0') {
        return Err("Paste a single-line SSH public key (e.g. ~/.ssh/id_ed25519.pub)".into());
    }
    let mut parts = trimmed.split_whitespace();
    let key_type = parts.next().unwrap_or("");
    let key_blob = parts.next().unwrap_or("");
    let allowed = matches!(
        key_type,
        "ssh-ed25519"
            | "ssh-rsa"
            | "ecdsa-sha2-nistp256"
            | "ecdsa-sha2-nistp384"
            | "ecdsa-sha2-nistp521"
            | "sk-ssh-ed25519@openssh.com"
            | "sk-ecdsa-sha2-nistp256@openssh.com"
    );
    if !allowed {
        return Err("Unsupported SSH public key type (expected ssh-ed25519, ssh-rsa, or ecdsa)".into());
    }
    if key_blob.len() < 32
        || !key_blob
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    {
        return Err("Malformed SSH public key body".into());
    }
    Ok(trimmed.to_owned())
}

pub(super) fn run_ssh_key_job(jobs: &Mutex<JobStore>, job: CommandJob, home: Option<&Path>) {
    let started = Instant::now();
    let result = home
        .ok_or_else(|| "Could not determine home directory".to_owned())
        .and_then(|home| authorize_ssh_key_in(home, &job.command));
    let (exit_code, stdout, error) = match result {
        Ok((true, total)) => (Some(0), format!("SSH key authorized ({total} total)"), None),
        Ok((false, total)) => (
            Some(0),
            format!("SSH key already authorized ({total} total)"),
            None,
        ),
        Err(err) => (None, String::new(), Some(err)),
    };
    let elapsed = started.elapsed().as_millis() as u64;
    jobs.lock()
        .unwrap_or_else(|e| e.into_inner())
        .finish(&job.id, exit_code, stdout, String::new(), error, elapsed);
}

pub fn authorize_ssh_key_in(home: &Path, raw_key: &str) -> Result<(bool, usize), String> {
    let clean = validate_ssh_public_key(raw_key)?;
    let mut parts = clean.split_whitespace();
    let needle_type = parts.next().unwrap_or("");
    let needle_blob = parts.next().unwrap_or("");

    let ssh_dir = home.join(".ssh");
    fs::create_dir_all(&ssh_dir).map_err(|e| format!("Cannot create ~/.ssh: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&ssh_dir, fs::Permissions::from_mode(0o700));
    }

    let auth_path = ssh_dir.join("authorized_keys");
    let existing = fs::read_to_string(&auth_path).unwrap_or_default();
    let already_present = existing.lines().any(|line| {
        let mut p = line.trim().split_whitespace();
        p.next() == Some(needle_type) && p.next() == Some(needle_blob)
    });

    if !already_present {
        let mut next = existing;
        if !next.is_empty() && !next.ends_with('\n') {
            next.push('\n');
        }
        next.push_str(&clean);
        next.push('\n');
        fs::write(&auth_path, next)
            .map_err(|e| format!("Cannot write authorized_keys: {e}"))?;
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&auth_path, fs::Permissions::from_mode(0o600));
    }

    Ok((!already_present, count_authorized_keys(home)))
}

pub(super) fn new_ssh_key_job(public_key: String) -> CommandJob {
    CommandJob {
        kind: JobKind::SshKey,
        ..new_job(public_key, false, CommandState::PendingApproval, None)
    }
}

pub(super) fn new_job(command: String, as_root: bool, state: CommandState, error: Option<String>) -> CommandJob {
    CommandJob {
        id: uuid::Uuid::new_v4().to_string(),
        kind: JobKind::Command,
        command,
        as_root,
        state,
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        error,
        created_at: Utc::now().format("%H:%M:%S").to_string(),
        duration_ms: None,
    }
}
