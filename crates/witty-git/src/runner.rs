//! One deadline for the entire query, a bounded stdout pipe and an isolated process group.
//! A worker never starts a second child before reaping the first.

use std::ffi::{OsStr, OsString};
use std::io::{ErrorKind, Read};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use witty_core::git::{Failure, Version};
use witty_platform::{Signal, signal_group, wait_readable};

use crate::Git;

/// The worker checks for cancellation even if the pipe is silent.
const POLL: Duration = Duration::from_millis(40);

/// Output with an explicit flag for commands cut short at the cap.
pub(super) struct Output {
    pub bytes: Vec<u8>,
    pub cut: bool,
}

pub(super) struct Run<'a> {
    pub git: &'a Git,
    pub folder: &'a str,
    pub deadline: Instant,
    pub cancelled: &'a dyn Fn() -> bool,
}

impl Run<'_> {
    pub fn at<'a>(&'a self, folder: &'a str) -> Run<'a> {
        Run {
            git: self.git,
            folder,
            deadline: self.deadline,
            cancelled: self.cancelled,
        }
    }

    pub(super) fn limit_discovery(&self, command: &mut Command) -> Result<(), Failure> {
        // A damaged or concurrently removed .git must never make Git walk up
        // into the enclosing checkout. Use the real parent even through aliases.
        let root = std::fs::canonicalize(self.folder).map_err(|_| Failure::Repository)?;
        if let Some(parent) = root.parent() {
            if parent.as_os_str().as_encoded_bytes().contains(&b':') {
                // The ceiling is a colon-separated list with no escaping. An
                // explicit local Git directory also disables upward discovery.
                command.arg(if root.join(".git").exists() {
                    "--git-dir=.git"
                } else {
                    "--git-dir=."
                });
            } else {
                command.env("GIT_CEILING_DIRECTORIES", parent);
            }
        }
        Ok(())
    }

    pub fn remaining(&self) -> Result<Duration, Failure> {
        if (self.cancelled)() {
            return Err(Failure::Cancelled);
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .ok_or(Failure::Timeout)
    }

    pub fn run(&self, args: &[&str], limit: usize) -> Result<Output, Failure> {
        self.paths(args, &[], limit, false)
    }

    pub fn paths(
        &self,
        args: &[&str],
        paths: &[&OsStr],
        limit: usize,
        one_is_success: bool,
    ) -> Result<Output, Failure> {
        self.remaining()?;
        let mut command = self.git();
        command.args([
            "--no-pager",
            "--literal-pathspecs",
            "--no-replace-objects",
            "--no-optional-locks",
            "--no-lazy-fetch",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "color.ui=false",
            "-c",
            "log.showSignature=false",
            "-c",
            "maintenance.auto=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-C",
            self.folder,
        ]);
        self.limit_discovery(&mut command)?;
        command.args(args).args(paths);
        match self.output(&mut command, limit)? {
            (Some(0) | None, output) => Ok(output),
            (Some(1), output) if one_is_success => Ok(output),
            // Git's usage error on an unsupported global option.
            (Some(129), _) => Err(self.refused()),
            (Some(_), _) => Err(Failure::Read),
        }
    }

    /// Why Git refused an option: it is too old, if it says so itself.
    pub(super) fn refused(&self) -> Failure {
        self.recent().err().unwrap_or(Failure::Unavailable)
    }

    /// Fails for a Git that is missing or says it is too old. One that says no version is left to the next command.
    pub(super) fn recent(&self) -> Result<(), Failure> {
        let mut command = self.git();
        command.arg("version");
        let (code, output) = self.output(&mut command, 256)?;
        let found = Version::parse(&String::from_utf8_lossy(&output.bytes))
            .filter(|found| code == Some(0) && *found < Version::REQUIRED);
        found.map_or(Ok(()), |found| Err(Failure::TooOld(found)))
    }

    /// Git without arguments, in an environment that lets it ask for nothing and reach no network.
    fn git(&self) -> Command {
        let mut command = Command::new("git");
        command
            .env_clear()
            .envs(self.git.env.iter().map(|(k, v)| (k, v)))
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        command
    }

    /// Runs `command` to its end, and gives its exit code; or `None` if it was stopped once it had printed `limit`
    /// bytes.
    fn output(
        &self,
        command: &mut Command,
        limit: usize,
    ) -> Result<(Option<i32>, Output), Failure> {
        let mut child = command.spawn().map_err(|e| {
            if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::PermissionDenied) {
                Failure::Unavailable
            } else {
                Failure::Read
            }
        })?;
        let mut bytes = Vec::new();
        let result = self.collect(&mut child, &mut bytes, limit);
        if let Ok(Some(code)) = result {
            return Ok((Some(code), Output { bytes, cut: false }));
        }
        // Still unreaped, so the pid cannot have been reused. Include slow or orphaned helpers.
        let _ = signal_group(child.id(), Signal::Kill);
        let _ = child.kill();
        let _ = child.wait();
        result?;
        Ok((None, Output { bytes, cut: true }))
    }

    /// None means the output filled up before EOF. All error paths leave reaping to the caller.
    fn collect(
        &self,
        child: &mut Child,
        bytes: &mut Vec<u8>,
        limit: usize,
    ) -> Result<Option<i32>, Failure> {
        let mut stdout = child.stdout.take().ok_or(Failure::Read)?;
        let mut buffer = [0u8; 8192];
        loop {
            if !wait_readable(&stdout, Some(self.remaining()?.min(POLL)))
                .map_err(|_| Failure::Read)?
            {
                continue;
            }
            let n = match stdout.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return Err(Failure::Read),
            };
            let keep = n.min(limit - bytes.len());
            bytes.extend_from_slice(&buffer[..keep]);
            if keep < n {
                return Ok(None);
            }
        }
        loop {
            if let Some(status) = child.try_wait().map_err(|_| Failure::Read)? {
                return Ok(Some(status.code().unwrap_or(-1)));
            }
            std::thread::sleep(self.remaining()?.min(Duration::from_millis(2)));
        }
    }
}

/// A caller cannot redirect Git to a different repository or supply a config through the environment.
/// Restrict PATH to absolute entries so a cwd cannot supply the executable.
pub(super) fn environment(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    let mut env: Vec<_> = vars
        .into_iter()
        .filter(|(k, v)| {
            !k.as_encoded_bytes().starts_with(b"GIT_")
                || (k == "GIT_CONFIG_NOSYSTEM" && v == "1")
                || k == "GIT_ALLOW_PROTOCOL"
        })
        .collect();
    for (k, v) in &mut env {
        if k == "PATH" {
            let safe = std::env::join_paths(std::env::split_paths(v).filter(|p| p.is_absolute()));
            // An empty PATH also searches the working directory.
            *v = safe
                .ok()
                .filter(|p| !p.is_empty())
                .unwrap_or_else(|| "/dev/null".into());
        }
    }
    env
}

#[cfg(test)]
mod tests;
