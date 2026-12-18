//! Waiting on a descriptor and on a child process. A [`ProcessHandle`] (a pidfd, Linux) names one process for
//! as long as it is unreaped, so a recycled pid is never signalled. [`Pollable`] lets callers hand a reader to
//! the waits without naming a descriptor type.

use std::io;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use rustix::process::{Pid, Signal as RxSignal, kill_process_group};
#[cfg(target_os = "linux")]
use rustix::process::{PidfdFlags, pidfd_open, pidfd_send_signal};
#[cfg(target_os = "linux")]
use std::os::fd::OwnedFd;

/// Sets `O_NONBLOCK` on `fd`'s open file description, so every descriptor duplicated from it
/// (or it from) becomes non-blocking too.
///
/// # Errors
/// Reading or setting the file status flags failed.
pub fn set_nonblocking(fd: impl AsFd) -> io::Result<()> {
    let flags = rustix::fs::fcntl_getfl(&fd)?;
    Ok(rustix::fs::fcntl_setfl(
        &fd,
        flags | rustix::fs::OFlags::NONBLOCK,
    )?)
}

mod sealed {
    use std::os::fd::{AsFd, BorrowedFd};

    /// The descriptor behind a [`Pollable`](super::Pollable); nothing outside this crate implements it.
    pub trait Sealed {
        fn poll_fd(&self) -> BorrowedFd<'_>;
    }

    impl<T: AsFd> Sealed for T {
        fn poll_fd(&self) -> BorrowedFd<'_> {
            self.as_fd()
        }
    }
}

/// Something the waits can poll for readability: a pipe, a socket, a PTY master or a child's output. Sealed, and
/// implemented for every owner of a Unix descriptor, so callers name no descriptor type.
pub trait Pollable: sealed::Sealed {}

impl<T: AsFd> Pollable for T {}

fn timespec_until(deadline: Option<Instant>) -> Option<Timespec> {
    deadline.map(|d| {
        let left = d.saturating_duration_since(Instant::now());
        Timespec {
            tv_sec: i64::try_from(left.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: i64::from(left.subsec_nanos()),
        }
    })
}

/// A deadline `timeout` from now; `None` (wait forever) if it is `None` or
/// does not fit in an `Instant`.
fn deadline_after(timeout: Option<Duration>) -> Option<Instant> {
    timeout.and_then(|t| Instant::now().checked_add(t))
}

/// Runs `poll_once` with the time left until `timeout` (`None` waits forever), and again with the time then left
/// each time it fails with EINTR. Any other failure is returned. The poll call is an argument so a test can script
/// an interrupted one.
pub(super) fn retry_interrupted<T>(
    timeout: Option<Duration>,
    mut poll_once: impl FnMut(Option<&Timespec>) -> Result<T, Errno>,
) -> io::Result<T> {
    let deadline = deadline_after(timeout);
    loop {
        let ts = timespec_until(deadline);
        match poll_once(ts.as_ref()) {
            Err(Errno::INTR) => {}
            other => return other.map_err(io::Error::from),
        }
    }
}

/// Waits until `reader` is readable (or hung up / errored, so a following read
/// reports it). `None` blocks; `Some(Duration::ZERO)` checks right now.
/// Returns `Ok(false)` on timeout. Interrupted waits (EINTR) are retried with
/// the remaining time.
///
/// # Errors
/// Any other `poll` failure.
#[allow(clippy::needless_pass_by_value)] // takes `&File`, `&OwnedFd` and the like, as `impl AsFd` did
pub fn wait_readable(reader: impl Pollable, timeout: Option<Duration>) -> io::Result<bool> {
    let fd = reader.poll_fd();
    retry_interrupted(timeout, |ts| {
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        poll(&mut fds, ts).map(|n| n > 0)
    })
}

/// Kills (`SIGKILL`) the process group `child` leads: a child spawned with `process_group(0)`, and every process
/// it started that stayed in its group. Call it before `child` is reaped: until then its pid, and so the group's
/// id, can't name a later process.
pub(crate) fn kill_group(child: &std::process::Child) {
    if let Some(pid) = i32::try_from(child.id())
        .ok()
        .and_then(rustix::process::Pid::from_raw)
    {
        // Fails only when the group is already empty.
        let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
    }
}

/// Signals [`ProcessHandle::send_signal`] and [`signal_group`] can deliver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    /// `SIGHUP`: the terminal went away.
    Hup,
    /// `SIGKILL`: cannot be caught or ignored.
    Kill,
    /// `SIGTERM`: asks the process to end.
    Term,
    /// `SIGWINCH`: the terminal's size changed.
    Winch,
}

impl Signal {
    fn to_rustix(self) -> RxSignal {
        match self {
            Self::Hup => RxSignal::HUP,
            Self::Kill => RxSignal::KILL,
            Self::Term => RxSignal::TERM,
            Self::Winch => RxSignal::WINCH,
        }
    }
}

/// Sends `sig` to every process of process group `pgrp` (`kill(-pgrp, sig)`), such as a terminal's
/// foreground group. A group with no process left is not an error. A group id names no process, so a
/// recycled id may reach another group: ask for the group (for example the PTY's foreground group) just
/// before signalling it.
///
/// # Errors
/// `InvalidInput` for 0 (our own group), 1 (`kill(-1)` reaches every process we may signal) and ids past
/// `i32::MAX`; otherwise any failure other than the group being gone.
pub fn signal_group(pgrp: u32, sig: Signal) -> io::Result<()> {
    let pgrp = i32::try_from(pgrp)
        .ok()
        .filter(|&p| p > 1)
        .and_then(Pid::from_raw)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a process group id"))?;
    match kill_process_group(pgrp, sig.to_rustix()) {
        Ok(()) | Err(Errno::SRCH) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// A handle on a process that stays valid (and cannot be confused with a
/// recycled pid) for as long as the process has not been reaped by its
/// parent. Close-on-exec. Becomes readable when the process exits.
///
/// Open it for a child before reaping it, or for any other process (such as
/// a socket's peer, see [`peer_pid`](crate::peer_pid)) right after learning
/// its pid: signals sent through it never reach a later process that reuses
/// the pid.
#[cfg(target_os = "linux")]
#[derive(Debug)]
pub struct ProcessHandle(pub(super) OwnedFd);

#[cfg(target_os = "linux")]
impl ProcessHandle {
    /// Opens a handle on process `pid`. Call it while the process is still
    /// unreaped.
    ///
    /// # Errors
    /// `pid` is invalid, the process is gone, or the kernel lacks `pidfd_open`.
    pub fn open(pid: u32) -> io::Result<Self> {
        let pid = i32::try_from(pid)
            .ok()
            .and_then(Pid::from_raw)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid pid"))?;
        Ok(Self(pidfd_open(pid, PidfdFlags::empty())?))
    }

    /// Takes ownership of a pidfd opened elsewhere, such as one received from another process. The
    /// caller vouches that `fd` is a pidfd: the waits on anything else report what it reports.
    #[must_use]
    pub fn from_owned(fd: OwnedFd) -> Self {
        Self(fd)
    }

    /// A close-on-exec copy of the handle's descriptor, to hand to another process (it names the same
    /// process).
    ///
    /// # Errors
    /// The `fcntl(F_DUPFD_CLOEXEC)` failed (for example, too many open files).
    pub fn try_clone(&self) -> io::Result<OwnedFd> {
        Ok(rustix::io::fcntl_dupfd_cloexec(&self.0, 0)?)
    }

    /// Sends `sig` to the process. A process that already exited is not an
    /// error.
    ///
    /// # Errors
    /// Any failure other than the process being gone.
    pub fn send_signal(&self, sig: Signal) -> io::Result<()> {
        match pidfd_send_signal(&self.0, sig.to_rustix()) {
            Ok(()) | Err(Errno::SRCH) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Waits up to `timeout` for the process to exit; `Ok(true)` once it
    /// has (it may not be reaped yet), `Ok(false)` on timeout.
    ///
    /// # Errors
    /// The `poll` failed.
    pub fn wait_exit(&self, timeout: Duration) -> io::Result<bool> {
        wait_readable(&self.0, Some(timeout))
    }

    /// True once the process has exited (it may not be reaped yet).
    #[must_use]
    pub fn has_exited(&self) -> bool {
        matches!(wait_readable(&self.0, Some(Duration::ZERO)), Ok(true))
    }
}

/// Which of the waited-on handles are ready.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ready {
    /// The reader has data, or hung up / errored (a read will report it).
    pub readable: bool,
    /// The process has exited.
    pub exited: bool,
    /// The waker was woken (never without one).
    pub woken: bool,
}

/// Waits until `reader` is readable, `child` has exited or `waker` (if any; the PTY reader's `Waker`, which another
/// thread wakes) is readable, or `timeout` passes (`None` waits forever; every field false means timeout). EINTR is
/// retried with the remaining time. A woken `Waker` stays readable until it is reset.
///
/// # Errors
/// Any other `poll` failure.
#[cfg(target_os = "linux")]
#[allow(clippy::needless_pass_by_value)] // takes `&File`, `&OwnedFd` and the like, as `impl AsFd` did
pub fn wait_readable_or_exit(
    reader: impl Pollable,
    child: &ProcessHandle,
    waker: Option<&dyn Pollable>,
    timeout: Option<Duration>,
) -> io::Result<Ready> {
    let fd = reader.poll_fd();
    // Without a waker the third entry is never polled: it only fills the array, so no wait allocates.
    let polled = if waker.is_some() { 3 } else { 2 };
    let waker = waker.map_or_else(|| child.0.as_fd(), |w| w.poll_fd());
    retry_interrupted(timeout, |ts| {
        let mut fds = [
            PollFd::new(&fd, PollFlags::IN),
            PollFd::new(&child.0, PollFlags::IN),
            PollFd::new(&waker, PollFlags::IN),
        ];
        let fds = &mut fds[..polled];
        poll(fds, ts).map(|_| Ready {
            readable: !fds[0].revents().is_empty(),
            exited: !fds[1].revents().is_empty(),
            woken: fds.get(2).is_some_and(|w| !w.revents().is_empty()),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    #[test]
    fn wait_readable_reports_data_and_timeout() {
        let (r, w) = rustix::pipe::pipe().unwrap();
        assert!(!wait_readable(&r, Some(Duration::ZERO)).unwrap());
        assert!(!wait_readable(&r, Some(Duration::from_millis(10))).unwrap());
        File::from(w).write_all(b"x").unwrap();
        assert!(wait_readable(&r, Some(Duration::ZERO)).unwrap());
        assert!(wait_readable(&r, None).unwrap());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pidfd_reports_exit_and_signals() {
        use std::process::Command;
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pidfd = ProcessHandle::open(child.id()).unwrap();
        assert!(!pidfd.has_exited());
        let (r, _w) = rustix::pipe::pipe().unwrap();
        let ready =
            wait_readable_or_exit(&r, &pidfd, None, Some(Duration::from_millis(20))).unwrap();
        assert_eq!(ready, Ready::default());
        pidfd.send_signal(Signal::Kill).unwrap();
        let ready = wait_readable_or_exit(&r, &pidfd, None, Some(Duration::from_secs(5))).unwrap();
        assert!(ready.exited && !ready.readable);
        assert!(pidfd.has_exited());
        child.wait().unwrap();
        // Signalling an exited (even reaped) process is not an error.
        pidfd.send_signal(Signal::Hup).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pidfd_sends_term() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::Command;
        // Killed and reaped on drop, so a failing assertion leaves no `sleep`.
        struct Guard(std::process::Child);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let mut child = Guard(Command::new("sleep").arg("30").spawn().unwrap());
        let pidfd = ProcessHandle::open(child.0.id()).unwrap();
        assert!(!pidfd.wait_exit(Duration::from_millis(20)).unwrap());
        pidfd.send_signal(Signal::Term).unwrap();
        assert!(pidfd.wait_exit(Duration::from_secs(5)).unwrap());
        let status = child.0.wait().unwrap();
        assert_eq!(status.signal(), Some(RxSignal::TERM.as_raw()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_cloned_handle_is_close_on_exec_and_names_the_same_process() {
        use std::process::Command;
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let handle = ProcessHandle::open(child.id()).unwrap();
        let clone = handle.try_clone().unwrap();
        let flags = rustix::io::fcntl_getfd(&clone).unwrap();
        assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
        let clone = ProcessHandle::from_owned(clone);
        drop(handle);
        assert!(!clone.has_exited());
        clone.send_signal(Signal::Kill).unwrap();
        assert!(clone.wait_exit(Duration::from_secs(5)).unwrap());
        child.wait().unwrap();
    }

    #[test]
    fn signal_group_signals_the_group_with_winch() {
        use std::os::unix::process::CommandExt;
        use std::process::Command;
        // The shell leads a group of its own and exits 7 on SIGWINCH; its `sleep` children share the group.
        // The trap may not be set yet when the first signal comes (the default action ignores it), so the
        // signal repeats until the shell is gone.
        let mut child = Command::new("sh")
            .args(["-c", "trap 'exit 7' WINCH; while :; do sleep 0.05; done"])
            .process_group(0)
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let status = loop {
            signal_group(child.id(), Signal::Winch).unwrap();
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the group never got SIGWINCH");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(status.code(), Some(7));
    }

    #[test]
    fn signal_group_refuses_our_own_group_and_every_process() {
        // `kill(0, _)` signals our own group and `kill(-1, _)` every process we may signal: neither is a group.
        for pgrp in [0, 1, u32::MAX] {
            let err = signal_group(pgrp, Signal::Winch).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{pgrp}");
        }
    }

    #[test]
    fn signalling_a_group_that_is_gone_is_not_an_error() {
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pgrp = child.id();
        child.wait().unwrap();
        // `true` ran in our group, never in a group of its own, and is reaped: no group has its id.
        signal_group(pgrp, Signal::Winch).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wait_readable_or_exit_reports_readable_data() {
        let (r, w) = rustix::pipe::pipe().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pidfd = ProcessHandle::open(child.id()).unwrap();
        File::from(w).write_all(b"x").unwrap();
        let ready = wait_readable_or_exit(&r, &pidfd, None, None).unwrap();
        assert!(ready.readable && !ready.exited);
        child.kill().unwrap();
        child.wait().unwrap();
    }

    /// A scripted `poll`: the timeouts it was handed, and the answers still to give.
    fn scripted<'a, T: 'a>(
        script: Vec<Result<T, Errno>>,
        seen: &'a mut Vec<Option<(i64, i64)>>,
    ) -> impl FnMut(Option<&Timespec>) -> Result<T, Errno> + 'a {
        let mut script = script.into_iter();
        move |ts| {
            seen.push(ts.map(|t| (t.tv_sec, t.tv_nsec)));
            script
                .next()
                .expect("the wait polled more often than scripted")
        }
    }

    #[test]
    fn an_interrupted_wait_is_retried_with_the_time_left() {
        // Two interrupts, then ready: three polls, the answer of the last.
        let mut seen = Vec::new();
        let got = retry_interrupted(
            Some(Duration::from_secs(60)),
            scripted(
                vec![Err(Errno::INTR), Err(Errno::INTR), Ok(true)],
                &mut seen,
            ),
        )
        .unwrap();
        assert!(got);
        assert_eq!(seen.len(), 3);
        let left: Vec<_> = seen.iter().map(|t| t.expect("a deadline").0).collect();
        assert!(left.iter().all(|&s| (58..=60).contains(&s)), "{left:?}");

        // No timeout stays no timeout on every retry.
        let mut seen = Vec::new();
        retry_interrupted(
            None,
            scripted(
                vec![Err(Errno::INTR), Err(Errno::INTR), Ok(true)],
                &mut seen,
            ),
        )
        .unwrap();
        assert_eq!(seen, [None, None, None]);

        // Interrupts until the deadline end as a timeout after a bounded number of polls: the
        // time left only shrinks, and a poll handed none left reports the timeout.
        let mut calls = 0u32;
        let mut last = i64::MAX;
        let got = retry_interrupted(Some(Duration::from_millis(30)), |ts| {
            calls += 1;
            assert!(calls < 1000, "the retry spins");
            let ts = ts.expect("a deadline");
            let nanos = ts.tv_sec * 1_000_000_000 + ts.tv_nsec;
            assert!(nanos <= last, "the time left grew: {nanos} after {last}");
            last = nanos;
            if nanos == 0 {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(5));
            Err(Errno::INTR)
        })
        .unwrap();
        assert!(!got, "a timeout");
        assert!(calls >= 2, "interrupted at least once");

        // Any other failure is returned at once.
        let mut seen = Vec::new();
        let err = retry_interrupted(None, scripted::<bool>(vec![Err(Errno::BADF)], &mut seen))
            .unwrap_err();
        assert_eq!(err.raw_os_error(), Some(Errno::BADF.raw_os_error()));
        assert_eq!(seen.len(), 1);
    }
}
