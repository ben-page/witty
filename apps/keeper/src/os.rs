//! The keeper's OS side of its seams: what it holds for a terminal ([`Held`]), and how it starts and reaps the
//! servers ([`OsProcesses`]).

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use witty_platform::{ChildExit, ProcessHandle, Signal, reap_any};
use witty_protocol::keeper::{Environment, KEEPER_MAX_ENV, decode_env};

use crate::{Hold, Processes};

/// What the keeper holds for a terminal: its PTY master copy and a handle on its
/// program.
#[derive(Debug)]
pub struct Held {
    master: OwnedFd,
    process: ProcessHandle,
}

impl Hold for Held {
    fn from_fds(master: OwnedFd, pidfd: OwnedFd) -> Self {
        Self {
            master,
            process: ProcessHandle::from_owned(pidfd),
        }
    }

    fn copies(&self) -> io::Result<[OwnedFd; 2]> {
        Ok([self.master.try_clone()?, self.process.try_clone()?])
    }

    fn has_exited(&self) -> bool {
        self.process.has_exited()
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

    /// Through a pidfd opened on the server: until the keeper reaps it, its pid names no other process.
    fn kill(&mut self, pid: u32) -> io::Result<()> {
        ProcessHandle::open(pid)?.send_signal(Signal::Kill)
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

/// Reads the environment a `StartServerEnv` carries: the whole file from its start (the starter's write left the
/// shared offset at the end), refused before reading if it is over `KEEPER_MAX_ENV`.
///
/// # Errors
/// The file could not be read, or is over the cap (`InvalidData`) or not an environment (`InvalidData`).
pub fn read_env(fd: OwnedFd) -> io::Result<Environment> {
    let mut file = File::from(fd);
    let len = file.metadata()?.len();
    if len > KEEPER_MAX_ENV as u64 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the environment is {len} bytes, over the {KEEPER_MAX_ENV} byte cap"),
        ));
    }
    file.seek(SeekFrom::Start(0))?;
    let mut bytes = Vec::new();
    file.take(len).read_to_end(&mut bytes)?;
    decode_env(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use std::io::Write;

    use witty_platform::memfd_of;
    use witty_protocol::keeper::encode_env;

    use super::*;

    /// A memory file holding `bytes`, as the starter leaves it: the shared offset at the end.
    fn file_of(bytes: &[u8]) -> OwnedFd {
        memfd_of(bytes).expect("memfd")
    }

    #[test]
    fn the_environment_is_read_whole_from_the_files_start() {
        let env = vec![
            (b"HOME".to_vec(), b"/home/u".to_vec()),
            (vec![0xfe, b'X'], vec![0xff, 0x00]),
        ];
        let bytes = encode_env(&env).expect("encode");
        // Written past its start: the offset is at the end, as the starter's write left it.
        let mut file = File::from(file_of(&[]));
        file.write_all(&bytes).expect("write");
        assert_eq!(read_env(OwnedFd::from(file)).expect("read"), env);
    }

    #[test]
    fn a_file_over_the_cap_is_refused_unread() {
        let file = File::from(file_of(&[]));
        file.set_len(KEEPER_MAX_ENV as u64 + 1).expect("len");
        let err = read_env(OwnedFd::from(file)).expect_err("refused");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{err}");
        // The length check's own words: a file read whole and refused by `decode_env` names the
        // "keeper environment" instead.
        assert!(err.to_string().starts_with("the environment is "), "{err}");
    }

    #[test]
    fn a_file_that_is_no_environment_is_refused() {
        let err = read_env(file_of(&[0xff, 0xff, 0xff])).expect_err("refused");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{err}");
    }
}
