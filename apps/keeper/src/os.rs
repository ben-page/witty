//! The keeper's OS side of its seams: what it holds for a terminal ([`Held`]), and how it starts and reaps the
//! servers ([`OsProcesses`]).

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use jetty_platform::{ChildExit, ProcessHandle, Signal, reap_any};

use crate::{Hold, Processes};

/// What the keeper holds for a terminal: its PTY master copy (until the terminal is ended) and a handle on its
/// program.
#[derive(Debug)]
pub struct Held {
    master: Option<OwnedFd>,
    process: ProcessHandle,
}

impl Hold for Held {
    fn from_fds(master: OwnedFd, pidfd: OwnedFd) -> Self {
        Self {
            master: Some(master),
            process: ProcessHandle::from_owned(pidfd),
        }
    }

    fn copies(&self) -> io::Result<[OwnedFd; 2]> {
        let master = self
            .master
            .as_ref()
            .ok_or_else(|| io::Error::other("the terminal was ended: its master is closed"))?;
        Ok([master.try_clone()?, self.process.try_clone()?])
    }

    fn has_exited(&self) -> bool {
        self.process.has_exited()
    }

    fn signal(&self, sig: Signal) -> io::Result<()> {
        self.process.send_signal(sig)
    }

    fn close_master(&mut self) {
        self.master = None;
    }
}

/// Starts servers as the keeper's children and reaps any child.
#[derive(Debug, Default)]
pub struct OsProcesses;

impl Processes for OsProcesses {
    /// Starts a server: its own process group, exactly the environment `env` (its starter's, none of the
    /// keeper's), in `/` (it uses no relative path, and a shell starts in its own folder or the home folder, so a
    /// server long-lived as the keeper pins no folder of a starter), stdin from `/dev/null`, stdout and stderr
    /// appended to `log`. Only its pid is kept: the `Child` is dropped (that neither kills nor waits), and the
    /// server is reaped through `reap_any`, which a `Child::wait` would race.
    fn spawn(
        &mut self,
        exe: &Path,
        args: &[OsString],
        env: &[(OsString, OsString)],
        log: &Path,
    ) -> io::Result<u32> {
        let (out, err) = log_stdio(log);
        let child = Command::new(exe)
            .args(args)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k, v)))
            .current_dir("/")
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()?;
        Ok(child.id())
    }

    fn reap(&mut self) -> io::Result<Option<(u32, ChildExit)>> {
        reap_any()
    }
}

/// A server's stdout and stderr: the log at `path`, or `/dev/null` (with a warning) when it cannot be opened, so
/// a bad log never stops a start.
fn log_stdio(path: &Path) -> (Stdio, Stdio) {
    match open_append(path).and_then(|log| Ok((log.try_clone()?, log))) {
        Ok((out, err)) => (out.into(), err.into()),
        Err(e) => {
            tracing::warn!(log = %path.display(), error = %e, "no server log; its output is discarded");
            (Stdio::null(), Stdio::null())
        }
    }
}

/// Opens `path` for appending, creating it private to the user.
///
/// # Errors
/// The open failed.
pub fn open_append(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
}
