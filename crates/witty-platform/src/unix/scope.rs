//! A control group of its own for a program (the port, [`ProcessScopes`]), and the spawn that holds the program back
//! until it is there ([`spawn_placed`]).
//!
//! `Command::spawn` returns only once the child has called `exec` or failed, so a second thread places the held child.
//! The two and the child signal each other through eventfds: the child writes its pid to one and waits for another.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use nix::libc;
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::io::Errno;
use witty_core::TerminalId;

use super::child::retry_interrupted;

#[cfg(feature = "systemd-scopes")]
mod systemd;
#[cfg(feature = "systemd-scopes")]
pub use systemd::SystemdScopes;

/// How long [`spawn_placed`] gives a placement.
pub const PLACE_LIMIT: Duration = Duration::from_millis(500);
/// How long a held child waits before it runs the program anyway. Longer than [`PLACE_LIMIT`], so it matters only
/// when the thread that should release the child is late.
const HOLD_LIMIT: Duration = Duration::from_secs(1);

/// What a group is for; its name comes from this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeLabel {
    /// The program of one terminal.
    Terminal(TerminalId),
    /// The server and its keeper.
    Server,
    /// A window started from outside every window.
    Window,
}

/// Why a process was not placed. It runs where it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ScopeError {
    /// The bus could not be reached, or the connection to it ended.
    #[error("the user's bus cannot be reached")]
    NoBus,
    /// The request was refused, or the process ended before it was placed.
    #[error("the scope was refused")]
    Refused,
    /// The process had not moved by the deadline.
    #[error("the process was not placed in time")]
    TimedOut,
    /// Not tried, because an earlier placement found no working bus.
    #[error("not tried again so soon after the bus failed")]
    Paused,
    /// The bus counts pids in another namespace, where this one could name an unrelated process.
    #[error("the bus sees other pids than this process does")]
    ForeignPids,
}

/// Puts a process in a control group of its own.
pub trait ProcessScopes: Send + Sync {
    /// Moves process `pid` into a new group for `label`. `Ok` once it has moved. Blocks the calling thread, and must
    /// return by `deadline`. Several threads may call it at once.
    ///
    /// An accepted race: a start cancelled while this runs ends the child and frees its pid. A request made between
    /// then and `deadline` can still go out for that pid, and would move another process of this user that the kernel
    /// has given it to since.
    ///
    /// # Errors
    /// Why the process was not placed.
    fn place(&self, pid: u32, label: ScopeLabel, deadline: Instant) -> Result<(), ScopeError>;
}

/// `cmd.spawn()`, with the child held before `exec` until `scopes` has placed it, failed, or run out of time
/// ([`PLACE_LIMIT`]). No failure to place or to hold the child fails the start: the program then runs unplaced. It
/// also runs once the child has waited 1 s, whatever `scopes` does.
///
/// A readable `cancelled` ends the held child, also when it has just been placed: nothing runs, and the error is
/// `ECANCELED`.
///
/// The hold runs after every `pre_exec` hook already on `cmd`. It applies to this start only; starting `cmd` again
/// with [`Command::spawn`] does not hold. This returns only after `scopes` has, so a `place` that outstays its
/// deadline delays the caller, though not the program.
///
/// # Errors
/// What [`Command::spawn`] returns, and `ECANCELED`.
pub fn spawn_placed(
    cmd: &mut Command,
    scopes: &dyn ProcessScopes,
    label: ScopeLabel,
    cancelled: Option<Arc<OwnedFd>>,
) -> io::Result<Child> {
    spawn_held(cmd, scopes, label, Hold::new(cancelled))
}

/// [`spawn_placed`] with the descriptors of its hold, or the failure to make them.
fn spawn_held(
    cmd: &mut Command,
    scopes: &dyn ProcessScopes,
    label: ScopeLabel,
    hold: io::Result<Hold>,
) -> io::Result<Child> {
    let hold = match hold {
        Ok(hold) => hold,
        Err(error) => {
            tracing::debug!(%error, "cannot hold a program back; starting it unplaced");
            return cmd.spawn();
        }
    };
    thread::scope(|s| {
        let placer = thread::Builder::new()
            .name("witty-hold".into())
            .spawn_scoped(s, || hold.place_reported(scopes, label));
        // Only now the hook: with no thread to release it, the child would wait in vain.
        let placer = match placer {
            Ok(placer) => placer,
            Err(error) => {
                tracing::debug!(%error, "cannot start the placing thread; starting the program unplaced");
                return cmd.spawn();
            }
        };
        let started = {
            let _done = SignalOnDrop(&hold.done);
            let _hook = hold_before_exec(cmd, &hold);
            cmd.spawn()
        };
        // Joined by hand: the scope would panic here for a thread that did.
        if placer.join().is_err() {
            tracing::warn!("placing a program panicked; it runs unplaced");
        }
        started
    })
}

/// The descriptors of one held start. All are close-on-exec, and only the caller of [`spawn_placed`] owns them.
struct Hold {
    /// The child's pid, once it is held.
    reported: OwnedFd,
    /// Lets the child go.
    release: OwnedFd,
    /// `spawn` has returned. Apart from `reported`, because an eventfd adds up what is written to it: anything more
    /// written there would make another process's pid.
    done: OwnedFd,
    /// The caller's cancel.
    cancelled: Option<Arc<OwnedFd>>,
}

impl Hold {
    fn new(cancelled: Option<Arc<OwnedFd>>) -> io::Result<Self> {
        Ok(Self {
            reported: event()?,
            release: event()?,
            done: event()?,
            cancelled,
        })
    }

    /// The placing thread: places the child that reports itself, and lets it go however that ends.
    fn place_reported(&self, scopes: &dyn ProcessScopes, label: ScopeLabel) {
        let _release = SignalOnDrop(&self.release);
        let Some(pid) = self.reported_pid() else {
            return;
        };
        if let Err(error) = scopes.place(pid, label, Instant::now() + PLACE_LIMIT) {
            tracing::debug!(pid, ?label, %error, "a program starts unplaced");
        }
    }

    /// Waits for the child's pid. `None` once `spawn` has returned or the start is cancelled, even when the child
    /// had reported: its pid may then be free for another process.
    fn reported_pid(&self) -> Option<u32> {
        let cancelled = self.cancelled.as_deref().unwrap_or(&self.done);
        let over = retry_interrupted(None, |timeout| {
            let mut fds = [
                PollFd::new(&self.done, PollFlags::IN),
                PollFd::new(cancelled, PollFlags::IN),
                PollFd::new(&self.reported, PollFlags::IN),
            ];
            poll(&mut fds, timeout)
                .map(|_| !fds[0].revents().is_empty() || !fds[1].revents().is_empty())
        });
        if !matches!(over, Ok(false)) {
            return None;
        }
        let mut pid = [0; 8];
        rustix::io::read(&self.reported, &mut pid).ok()?;
        u32::try_from(u64::from_ne_bytes(pid)).ok()
    }
}

/// An eventfd at 0: not readable until something is written.
fn event() -> io::Result<OwnedFd> {
    Ok(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?)
}

/// Makes `event` readable.
fn signal(event: &OwnedFd) {
    // Nothing but EINTR can fail for 8 bytes to an eventfd that is written once.
    while rustix::io::write(event, &1_u64.to_ne_bytes()) == Err(Errno::INTR) {}
}

/// Signals its event when dropped, so a panic does too.
struct SignalOnDrop<'a>(&'a OwnedFd);

impl Drop for SignalOnDrop<'_> {
    fn drop(&mut self) {
        signal(self.0);
    }
}

/// Turns the hook of [`hold_before_exec`] off when dropped. The hook stays on its `Command`, and in a later start the
/// numbers it holds may name other descriptors.
struct HookGuard(Arc<AtomicBool>);

impl Drop for HookGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// Makes the child report its pid and wait before `exec`, in starts made while the guard lives.
#[allow(unsafe_code)]
fn hold_before_exec(cmd: &mut Command, hold: &Hold) -> HookGuard {
    let on = Arc::new(AtomicBool::new(true));
    let guard = HookGuard(Arc::clone(&on));
    // Numbers, not owners: what the hook owned would stay open for as long as `cmd` lives. The caller keeps `hold`
    // until `spawn` has returned.
    let reported = hold.reported.as_raw_fd();
    let release = hold.release.as_raw_fd();
    // `poll` passes over -1.
    let cancelled = hold.cancelled.as_ref().map_or(-1, AsRawFd::as_raw_fd);
    // SAFETY: the hook runs between `fork` and `exec` in a possibly multi-threaded program. It reads an atomic and
    // makes async-signal-safe calls (`getpid`, `write`, `poll`, `clock_gettime`) on stack storage and on descriptors
    // that are open while the guard lives. It allocates nothing, takes no lock and cannot panic; its `io::Error` holds
    // only an OS error code.
    unsafe {
        cmd.pre_exec(move || {
            if on.load(Ordering::Relaxed)
                && report_pid(reported)
                && wait_held(release, cancelled, HOLD_LIMIT) == Verdict::Cancel
            {
                return Err(io::Error::from_raw_os_error(libc::ECANCELED));
            }
            Ok(())
        });
    }
    guard
}

/// Writes this process's pid to the eventfd `to`. False when it could not, so no one will release this process. For a
/// forked child: async-signal-safe.
#[allow(unsafe_code)]
fn report_pid(to: RawFd) -> bool {
    // SAFETY: takes no argument and cannot fail.
    let pid = unsafe { libc::getpid() };
    let pid = u64::from(pid.unsigned_abs()).to_ne_bytes();
    // SAFETY: `pid` is 8 readable bytes for the length of the call; the kernel checks the descriptor.
    let written = unsafe { libc::write(to, pid.as_ptr().cast(), pid.len()) };
    usize::try_from(written) == Ok(pid.len())
}

/// How a held child goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    /// It runs the program.
    Run,
    /// It ends.
    Cancel,
}

/// Waits until `release` or `cancelled` (-1 for none) is readable, or `limit` has passed. `cancelled` wins when both
/// are. For a forked child: async-signal-safe.
#[allow(unsafe_code)]
fn wait_held(release: RawFd, cancelled: RawFd, limit: Duration) -> Verdict {
    const NANOS_PER_MILLI: u64 = 1_000_000;
    let entry = |fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let limit = u64::try_from(limit.as_nanos()).unwrap_or(u64::MAX);
    let ends = clock_ns().saturating_add(limit);
    let mut fds = [entry(cancelled), entry(release)];
    loop {
        let left = ends.saturating_sub(clock_ns());
        let timeout =
            libc::c_int::try_from(left.div_ceil(NANOS_PER_MILLI)).unwrap_or(libc::c_int::MAX);
        // SAFETY: `fds` is two initialised entries, writable for the length of the call; the kernel checks the
        // descriptors in them.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) };
        if ready > 0 && fds[0].revents != 0 {
            return Verdict::Cancel;
        }
        let interrupted =
            ready < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR);
        if !interrupted || left == 0 {
            return Verdict::Run;
        }
    }
}

/// `CLOCK_MONOTONIC` in nanoseconds. For a forked child: async-signal-safe, which `Instant` and `rustix` do not
/// promise.
#[allow(unsafe_code)]
fn clock_ns() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is one writable `timespec`. The call cannot fail for this clock, and `now` is initialised if it did.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut now) };
    let secs = u64::try_from(now.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(now.tv_nsec).unwrap_or(0);
    secs.saturating_mul(1_000_000_000).saturating_add(nanos)
}

#[cfg(test)]
mod tests;
