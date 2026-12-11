//! The subreaper (Linux): a process that becomes the parent of every orphan below it, so it can reap them and
//! learn how they ended. The keeper is one, so a terminal's shell outlives a crashed server as its child.

use std::io;

use rustix::io::Errno;
use rustix::process::{WaitOptions, getpid, set_child_subreaper, wait};

/// How a child process ended. Named apart from `std::process::ExitCode` (a status this process returns).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildExit {
    /// It exited with this code (`exit(code)`).
    Code(i32),
    /// A signal of this number ended it.
    Signal(i32),
}

/// Makes this process a child subreaper (`PR_SET_CHILD_SUBREAPER`): an orphan anywhere below it becomes its
/// child, not init's, and [`reap_any`] reaps it. Lasts for the life of the process and is not inherited.
///
/// # Errors
/// The `prctl` failed.
pub fn become_subreaper() -> io::Result<()> {
    // The kernel reads the argument as a flag: any non-zero value sets it, and rustix passes `None` as 0, which
    // clears it. Our own pid is a non-zero value at hand.
    Ok(set_child_subreaper(Some(getpid()))?)
}

/// Reaps one child that has exited, without waiting: its pid and how it ended. `None` when no child has
/// exited, or there is no child at all (`ECHILD`). Any child counts, so a caller that also waits on a child of
/// its own (`std::process::Child::wait`) races this; such a caller reaps only through here. Interrupted calls
/// (EINTR) are retried.
///
/// # Errors
/// Any other `waitpid` failure.
pub fn reap_any() -> io::Result<Option<(u32, ChildExit)>> {
    loop {
        let (pid, status) = match wait(WaitOptions::NOHANG) {
            Ok(Some(reaped)) => reaped,
            Ok(None) | Err(Errno::CHILD) => return Ok(None),
            Err(Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
        };
        let exit = if let Some(code) = status.exit_status() {
            ChildExit::Code(code)
        } else if let Some(sig) = status.terminating_signal() {
            ChildExit::Signal(sig)
        } else {
            // Without `WUNTRACED` or `WCONTINUED` only an ended child is reported; anything else was not reaped.
            continue;
        };
        let pid = u32::try_from(pid.as_raw_pid())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "negative pid"))?;
        return Ok(Some((pid, exit)));
    }
}
