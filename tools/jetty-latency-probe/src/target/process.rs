//! What every target's launch shares: the command line, the children it starts and the `/proc/net/unix`
//! checks that tell a server is listening.
//!
//! Each child gets its own process group, so a Ctrl-C in the probe's terminal
//! reaches only the probe, which then stops typing before the targets go
//! away. [`Children`] kills each child's whole process group on drop, which
//! also catches processes a `--cmd` shell forked. A process that leaves its
//! group (`setsid`) is out of that kill's reach.
//!
//! Each child also gets `SIGKILL` if the probe dies without dropping them
//! (a kill, a crash), through [`jetty_platform::die_with_parent`]. That
//! signal follows the thread that spawned the child, so a launch runs on a
//! thread that outlives its targets, and it covers only the child itself: a
//! `--cmd` whose `sh` forks its terminal instead of `exec`-ing it leaves that
//! terminal running if the probe is killed. The group kill on drop still
//! covers it when the probe exits normally.

use std::ffi::OsString;
use std::fs::File;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{
    Pid, Signal, WaitId, WaitIdOptions, WaitIdStatus, kill_process_group, waitid,
};

use super::TargetError;

/// How long to wait for a server to start listening.
const READY_TIMEOUT: Duration = Duration::from_secs(5);
/// How often to look for the server's socket while waiting.
const READY_POLL: Duration = Duration::from_millis(10);

/// A program and its arguments, ready to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandLine {
    /// The program to run.
    pub program: OsString,
    /// Its arguments.
    pub args: Vec<OsString>,
}

impl CommandLine {
    pub(super) fn new(program: impl Into<OsString>, args: &[&str]) -> Self {
        Self {
            program: program.into(),
            args: args.iter().map(OsString::from).collect(),
        }
    }
}

/// True if some row of the `/proc/net/unix` table is a listening socket whose
/// path (8th column) `at` accepts: its flags (4th column) carry
/// `__SO_ACCEPTCON` (`00010000`, set by `listen()`) and its state (6th) is
/// unconnected (`01`). A socket that is only bound has flags `00000000`.
fn listening(table: &str, at: impl Fn(&str) -> bool) -> bool {
    table.lines().skip(1).any(|line| {
        let cols: Vec<&str> = line.split_whitespace().collect();
        cols.get(3) == Some(&"00010000")
            && cols.get(5) == Some(&"01")
            && cols.get(7).is_some_and(|path| at(path))
    })
}

/// True if the `/proc/net/unix` table lists abstract socket `name` that is
/// listening.
///
/// `interprocess` maps a namespaced name to the Linux abstract namespace
/// unchanged; the table shows it as `@name` in the last (path) column.
pub(super) fn abstract_socket_listening(table: &str, name: &str) -> bool {
    listening(table, |path| path.strip_prefix('@') == Some(name))
}

/// True if the `/proc/net/unix` table lists a socket bound at `path` that is
/// listening, by the same columns as `listening`: a socket that is only bound
/// does not count.
pub(super) fn path_socket_listening(table: &str, path: &Path) -> bool {
    listening(table, |p| Path::new(p) == path)
}

/// The [`Command`] for `line` with `env` set on top of the inherited
/// environment: no stdin, stdout discarded (stderr kept for diagnostics), in
/// a new process group, killed if the thread that spawns it ends.
pub(super) fn command(line: &CommandLine, env: &[(OsString, OsString)]) -> Command {
    let mut cmd = Command::new(&line.program);
    cmd.envs(env.iter().map(|(k, v)| (k, v)))
        .args(&line.args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .process_group(0);
    jetty_platform::die_with_parent(&mut cmd);
    cmd
}

/// The children of one launch, in start order; each leads its process group.
/// Dropping them kills and reaps every one, last started first (a client
/// before its server), with each child's whole process group.
#[derive(Default)]
pub(super) struct Children {
    /// `(name, child)` in start order.
    list: Vec<(String, Child)>,
}

impl Children {
    /// Starts `line` as one more child named `name`, with `env` added and
    /// its stderr written to `log` if given (else inherited).
    pub(super) fn start(
        &mut self,
        name: &str,
        line: &CommandLine,
        env: &[(OsString, OsString)],
        log: Option<&Path>,
    ) -> Result<(), TargetError> {
        let mut cmd = command(line, env);
        if let Some(log) = log {
            cmd.stderr(File::create(log).map_err(TargetError::io("creating a child's log"))?);
        }
        let child = cmd.spawn().map_err(|source| TargetError::Spawn {
            name: name.to_owned(),
            program: line.program.to_string_lossy().into_owned(),
            source,
        })?;
        self.list.push((name.to_owned(), child));
        Ok(())
    }

    /// Waits until `listening` accepts the `/proc/net/unix` table, failing if
    /// a child exits or [`READY_TIMEOUT`] passes; `server` names the server
    /// in the error.
    pub(super) fn wait_for_socket(
        &mut self,
        server: &str,
        listening: impl Fn(&str) -> bool,
    ) -> Result<(), TargetError> {
        let deadline = Instant::now() + READY_TIMEOUT;
        loop {
            self.check_alive()?;
            let table = std::fs::read_to_string("/proc/net/unix")
                .map_err(TargetError::io("reading /proc/net/unix"))?;
            if listening(&table) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(TargetError::NotListening {
                    server: server.to_owned(),
                    within: READY_TIMEOUT,
                });
            }
            thread::sleep(READY_POLL);
        }
    }

    /// Checks that no child has exited (a dead target means typed keys would
    /// go to some other window). An exited child is left unreaped, so its
    /// pid, which is also its group id, stays reserved until
    /// [`kill_and_reap`] has signalled the group.
    ///
    /// # Errors
    /// [`TargetError::Exited`] naming the child and its exit status, or
    /// [`TargetError::Io`] if querying a child failed.
    pub(super) fn check_alive(&mut self) -> Result<(), TargetError> {
        for (name, child) in &self.list {
            let peek = waitid(
                WaitId::Pid(Pid::from_child(child)),
                WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT,
            )
            .map_err(|errno| TargetError::io("querying a child process")(errno.into()))?;
            if let Some(status) = peek {
                return Err(TargetError::Exited {
                    name: name.clone(),
                    status: exit_status(&status),
                });
            }
        }
        Ok(())
    }

    /// Kills and reaps every child, last started first. Does it once: a
    /// second call, and the drop after it, find no children.
    pub(super) fn kill_all(&mut self) {
        self.kill_each(kill_and_reap);
    }

    /// Calls `kill` once per child, last started first, and leaves the list
    /// empty.
    fn kill_each(&mut self, mut kill: impl FnMut(&str, Child)) {
        for (name, child) in self.list.drain(..).rev() {
            kill(&name, child);
        }
    }
}

/// The [`ExitStatus`] for a `waitid` status, in `wait` status encoding: the
/// exit code in bits 8..16; else the terminating signal (plus the core-dump
/// bit `0x80`); else, for a stop, `(signal << 8) | 0x7f`; for a continue,
/// `0xffff`. `check_alive` asks only for exits, so the last two cannot occur;
/// they are encoded faithfully rather than as a success. Never panics.
fn exit_status(status: &WaitIdStatus) -> ExitStatus {
    let raw = if let Some(code) = status.exit_status() {
        (code & 0xff) << 8
    } else if let Some(signal) = status.terminating_signal() {
        let core = if status.dumped() { 0x80 } else { 0 };
        signal | core
    } else if let Some(signal) = status.stopping_signal() {
        ((signal & 0xff) << 8) | 0x7f
    } else {
        0xffff
    };
    ExitStatus::from_raw(raw)
}

/// Kills `child`'s process group, else `child` alone, and reaps it.
fn kill_and_reap(_name: &str, mut child: Child) {
    // The child leads its own group (`process_group(0)`), so its pid
    // is the group id. Nothing has reaped it before this `wait`
    // (`check_alive` only peeks), so even an exited child's pid stays
    // reserved as a zombie and cannot be some other group's id yet. An
    // error means the group is gone; then fall back to the child alone.
    // Nothing to report from either.
    let group = Pid::from_child(&child);
    if kill_process_group(group, Signal::KILL).is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
}

impl Drop for Children {
    fn drop(&mut self) {
        self.kill_all();
    }
}

#[cfg(test)]
mod tests;
