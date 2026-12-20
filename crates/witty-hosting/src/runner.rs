//! Supervised CLI execution with isolated process groups, bounded pipes, cancellation, and
//! strict scrubbing of ambient hosting environment variables.

use std::ffi::{OsStr, OsString};
use std::io::{ErrorKind, Read, Write};
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use tempfile::TempDir;
use witty_core::hosting::{HostingError, ProviderKind};
use witty_platform::{Signal, signal_group, wait_readable};

/// Default per-request deadline across CLI subprocesses.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);
/// Default maximum stdout bytes buffered from one API response (2 MiB).
pub const DEFAULT_MAX_STDOUT: usize = 2 * 1024 * 1024;
/// Default maximum stderr bytes buffered from one CLI invocation (64 KiB).
pub const DEFAULT_MAX_STDERR: usize = 64 * 1024;
/// Cancellation poll interval while waiting for pipe readability.
const POLL: Duration = Duration::from_millis(40);

/// Configuration for a CLI-backed hosting adapter.
#[derive(Clone, Debug)]
pub struct CliConfig {
    /// Executable name (resolved on sanitized `PATH`) or absolute path (in tests).
    pub program: OsString,
    /// Per-request deadline.
    pub timeout: Duration,
    /// Maximum stdout bytes accepted before terminating the child with [`HostingError::OutputLimit`].
    pub max_stdout: usize,
    /// Maximum stderr bytes kept for diagnostics.
    pub max_stderr: usize,
    /// Sanitized base environment passed to child processes.
    pub base_env: Vec<(OsString, OsString)>,
    /// Optional explicit config directory (for isolated tests); when `None`, inherits the user's
    /// default config location during discovery/token lookup.
    pub config_dir: Option<OsString>,
}

impl CliConfig {
    /// Create a production configuration resolving `program` on a sanitized `PATH`.
    #[must_use]
    pub fn for_program(program: impl Into<OsString>) -> Self {
        Self {
            program: program.into(),
            timeout: DEFAULT_TIMEOUT,
            max_stdout: DEFAULT_MAX_STDOUT,
            max_stderr: DEFAULT_MAX_STDERR,
            base_env: sanitize_env(std::env::vars_os()),
            config_dir: None,
        }
    }

    /// Build a sanitized environment from an explicit iterator (used in tests).
    #[must_use]
    pub fn with_env(mut self, vars: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        self.base_env = sanitize_env(vars);
        self
    }

    /// Append a non-secret environment variable after sanitization (used in tests for log paths).
    #[must_use]
    pub fn with_extra_env(mut self, key: impl Into<OsString>, val: impl Into<OsString>) -> Self {
        self.base_env.push((key.into(), val.into()));
        self
    }

    /// Override the CLI's config directory (used in tests).
    #[must_use]
    pub fn with_config_dir(mut self, dir: impl Into<OsString>) -> Self {
        self.config_dir = Some(dir.into());
        self
    }

    /// Override the per-request timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Override the maximum stdout cap.
    #[must_use]
    pub fn with_max_stdout(mut self, max_stdout: usize) -> Self {
        self.max_stdout = max_stdout;
        self
    }
}

pub(crate) struct RunOutput {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Remove ambient hosting token/host overrides and restrict `PATH` to absolute directories.
pub(crate) fn sanitize_env(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = vars
        .into_iter()
        .filter(|(k, _)| !is_scrubbed_env_key(k))
        .collect();
    for (k, v) in &mut env {
        if k == "PATH" {
            let safe = std::env::join_paths(std::env::split_paths(v).filter(|p| p.is_absolute()));
            *v = safe
                .ok()
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "/dev/null".into());
        }
    }
    env
}

fn is_scrubbed_env_key(key: &OsStr) -> bool {
    let bytes = key.as_encoded_bytes();
    bytes.starts_with(b"GH_")
        || bytes.starts_with(b"GITHUB_")
        || bytes.starts_with(b"GITLAB_")
        || bytes.starts_with(b"GLAB_")
        || matches!(
            bytes,
            b"OAUTH_TOKEN"
                | b"GIT_TERMINAL_PROMPT"
                | b"GIT_ASKPASS"
                | b"SSH_ASKPASS"
                | b"NO_COLOR"
                | b"CLICOLOR"
                | b"CLICOLOR_FORCE"
        )
}

pub(crate) fn run_cli(
    provider: ProviderKind,
    config: &CliConfig,
    args: &[&OsStr],
    extra_env: &[(&str, &OsStr)],
    stdin_bytes: Option<&[u8]>,
    secrets: &[&str],
    cancelled: &dyn Fn() -> bool,
) -> Result<RunOutput, HostingError> {
    if cancelled() {
        return Err(HostingError::Cancelled);
    }
    let deadline = Instant::now() + config.timeout;

    // Neutral empty working directory so `gh` / `glab` never infer repository/host from `.git`.
    let neutral_dir = TempDir::new()
        .map_err(|e| HostingError::Provider(format!("cannot create neutral directory: {e}")))?;

    let mut cmd = Command::new(&config.program);
    cmd.env_clear()
        .envs(config.base_env.iter().map(|(k, v)| (k, v)))
        .current_dir(neutral_dir.path())
        .stdin(if stdin_bytes.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for &(k, v) in extra_env {
        cmd.env(k, v);
    }
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = cmd.args(args).spawn().map_err(|e| {
        if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied) {
            HostingError::CliUnavailable { provider }
        } else {
            HostingError::Provider(format!("failed to start {provider} CLI: {}", e.kind()))
        }
    })?;

    let child_stdin = child.stdin.take();
    let child_stdout = child.stdout.take();
    let child_stderr = child.stderr.take();
    let max_stderr = config.max_stderr;
    let max_stdout = config.max_stdout;

    let mut stdout_buf = Vec::new();
    let mut stderr_buf = Vec::new();

    let status_res = std::thread::scope(|scope| {
        let stdin_handle = child_stdin.zip(stdin_bytes).map(|(mut pipe, bytes)| {
            scope.spawn(move || {
                let _ = pipe.write_all(bytes);
                let _ = pipe.flush();
                drop(pipe);
            })
        });

        let stderr_handle = child_stderr.map(|mut pipe| {
            scope.spawn(move || {
                let mut out = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    match pipe.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            if out.len() < max_stderr {
                                let keep = n.min(max_stderr - out.len());
                                out.extend_from_slice(&chunk[..keep]);
                            }
                        }
                        Err(e) if e.kind() == ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
                out
            })
        });

        let collect_res = collect_stdout(
            &mut child,
            child_stdout,
            &mut stdout_buf,
            max_stdout,
            deadline,
            cancelled,
        );

        if collect_res.is_err() {
            terminate_and_reap(&mut child);
        }

        if let Some(handle) = stdin_handle {
            let _ = handle.join();
        }
        if let Some(handle) = stderr_handle
            && let Ok(bytes) = handle.join()
        {
            stderr_buf = bytes;
        }
        collect_res
    });

    match status_res {
        Ok(code) => Ok(RunOutput {
            code,
            stdout: stdout_buf,
            stderr: redact_bytes(&stderr_buf, secrets),
        }),
        Err(err) => Err(err),
    }
}

fn collect_stdout(
    child: &mut Child,
    stdout: Option<std::process::ChildStdout>,
    bytes: &mut Vec<u8>,
    limit: usize,
    deadline: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<i32, HostingError> {
    let mut stdout = stdout.ok_or_else(|| HostingError::Provider("missing stdout pipe".into()))?;
    let mut buf = [0u8; 8192];

    loop {
        let wait = remaining(deadline, cancelled)?.min(POLL);
        if !wait_readable(&stdout, Some(wait))
            .map_err(|_| HostingError::Provider("failed waiting on CLI output".into()))?
        {
            continue;
        }
        let n = match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(HostingError::Provider("failed reading CLI output".into())),
        };
        if bytes.len().saturating_add(n) > limit {
            return Err(HostingError::OutputLimit);
        }
        bytes.extend_from_slice(&buf[..n]);
    }

    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|_| HostingError::Provider("failed waiting for CLI exit".into()))?
        {
            return Ok(status.code().unwrap_or(-1));
        }
        let wait = remaining(deadline, cancelled)?.min(Duration::from_millis(5));
        std::thread::sleep(wait);
    }
}

fn remaining(deadline: Instant, cancelled: &dyn Fn() -> bool) -> Result<Duration, HostingError> {
    if cancelled() {
        return Err(HostingError::Cancelled);
    }
    deadline
        .checked_duration_since(Instant::now())
        .ok_or(HostingError::Timeout)
}

fn terminate_and_reap(child: &mut Child) {
    let _ = signal_group(child.id(), Signal::Kill);
    let _ = child.kill();
    let _ = child.wait();
}

const TOKEN_PREFIXES: &[&str] = &[
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "gloas-",
    "gldt-",
];

/// Scrub explicit secrets, known hosting token prefixes, and control characters from diagnostic text.
pub(crate) fn redact_secrets(text: &str, secrets: &[&str]) -> String {
    let mut cleaned = scrub_known_tokens(text, secrets);
    cleaned = cleaned
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut compact = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    witty_core::truncate_chars(&mut compact, 240);
    compact
}

fn scrub_known_tokens(text: &str, secrets: &[&str]) -> String {
    let mut out = text.to_owned();
    for &secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret, "[REDACTED]");
        }
    }
    for &prefix in TOKEN_PREFIXES {
        while let Some(pos) = out.find(prefix) {
            let tail = &out[pos + prefix.len()..];
            let tok_len = tail
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
                .count();
            out.replace_range(pos..pos + prefix.len() + tok_len, "[REDACTED]");
        }
    }
    out
}

fn redact_bytes(bytes: &[u8], secrets: &[&str]) -> Vec<u8> {
    let text = String::from_utf8_lossy(bytes);
    scrub_known_tokens(&text, secrets).into_bytes()
}
