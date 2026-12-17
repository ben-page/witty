//! The probe's own terminal, with echo off while it measures.
//!
//! Calibration types `.` through a virtual keyboard. If no target window has
//! focus, those keys reach the terminal the probe runs in, which would echo
//! them, and calibration would lock onto that echo. [`EchoOff`] clears `ECHO`
//! on the controlling terminal while it is held, so such a run sees no change
//! and fails with `NothingChanged` instead of measuring the wrong window.
//!
//! A process outside its controlling terminal's foreground process group (a
//! background job, or one started by `timeout` in a script) that changes or
//! flushes that terminal gets `SIGTTOU`, which stops it. So [`EchoOff`] leaves
//! the terminal alone there: taking it fails, and a guard dropped there
//! neither flushes nor restores. A terminal that is not the process's
//! controlling one can't stop it, and is used as usual. The limit: the group
//! is checked right before the change, so a probe moved to the background
//! between the two is still stopped (`fg` continues it).

use std::io;
use std::os::fd::OwnedFd;

use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::process::getpgrp;
use rustix::termios::{self, LocalModes, OptionalActions, QueueSelector, Termios};

/// Holds a terminal with `ECHO` cleared; dropping it discards the input typed
/// meanwhile and restores the saved settings, unless the process is in the
/// background by then.
#[derive(Debug)]
pub struct EchoOff {
    tty: OwnedFd,
    saved: Termios,
}

impl EchoOff {
    /// Clears `ECHO` (only: `ICANON` and `ISIG` stay) on `tty`, saving its
    /// settings. `Ok(None)` when `tty` is not a terminal.
    ///
    /// # Errors
    /// - The process is in the background of `tty`, its controlling terminal;
    ///   the terminal is left as it was.
    /// - Reading or setting the terminal's attributes failed for a reason other
    ///   than `tty` not being a terminal.
    pub fn on(tty: OwnedFd) -> io::Result<Option<Self>> {
        let saved = match termios::tcgetattr(&tty) {
            Ok(saved) => saved,
            Err(Errno::NOTTY) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if in_background(&tty) {
            return Err(io::Error::other("the probe runs in the background"));
        }
        let mut quiet = saved.clone();
        quiet.local_modes.remove(LocalModes::ECHO);
        termios::tcsetattr(&tty, OptionalActions::Now, &quiet)?;
        Ok(Some(Self { tty, saved }))
    }

    /// [`EchoOff::on`] for the process's controlling terminal. `Ok(None)` when
    /// there is none.
    ///
    /// # Errors
    /// Opening `/dev/tty` failed for a reason other than there being no
    /// controlling terminal, or [`EchoOff::on`] failed.
    pub fn controlling_terminal() -> io::Result<Option<Self>> {
        match rustix::fs::open(
            "/dev/tty",
            OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(tty) => Self::on(tty),
            Err(Errno::NXIO | Errno::NODEV | Errno::NOENT) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

/// Whether changing `tty` would stop this process: `tty` is its controlling
/// terminal, and another process group is in the foreground there.
fn in_background(tty: &OwnedFd) -> bool {
    match termios::tcgetpgrp(tty) {
        Ok(foreground) => foreground != getpgrp(),
        // The foreground group has no pid here (it is in another pid
        // namespace), so it isn't this process's.
        Err(Errno::OPNOTSUPP) => true,
        // `ENOTTY`: not the controlling terminal. After any other error (a
        // hung-up terminal's `EIO`) a change fails too, without a signal.
        Err(_) => false,
    }
}

impl Drop for EchoOff {
    /// Discards what was typed while held (it never echoed, and the shell must
    /// not read it), then restores the settings. A hung-up terminal gives
    /// `EIO`; there is nothing to do about that, so errors are dropped. In the
    /// background it does neither: the terminal is in use by another job.
    fn drop(&mut self) {
        if in_background(&self.tty) {
            return;
        }
        let _ = termios::tcflush(&self.tty, QueueSelector::IFlush);
        let _ = termios::tcsetattr(&self.tty, OptionalActions::Now, &self.saved);
    }
}

#[cfg(test)]
mod background_tests;

#[cfg(test)]
mod tests {
    use std::os::fd::AsFd;

    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use rustix::time::Timespec;

    use super::*;

    /// A pty pair: (master, slave). The slave is non-blocking.
    pub(super) fn pty() -> (OwnedFd, OwnedFd) {
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).expect("openpt");
        grantpt(&master).expect("grantpt");
        unlockpt(&master).expect("unlockpt");
        let name = ptsname(&master, Vec::new()).expect("ptsname");
        let slave = rustix::fs::open(
            name.as_c_str(),
            OFlags::RDWR | OFlags::NOCTTY | OFlags::NONBLOCK,
            Mode::empty(),
        )
        .expect("open slave");
        (master, slave)
    }

    pub(super) fn local_modes(fd: &OwnedFd) -> LocalModes {
        termios::tcgetattr(fd).expect("tcgetattr").local_modes
    }

    #[test]
    fn echo_is_off_while_held_and_restored_after() {
        let (_master, slave) = pty();
        let own = rustix::io::fcntl_dupfd_cloexec(&slave, 3).expect("dup");
        let before = local_modes(&slave);
        assert!(before.contains(LocalModes::ECHO), "a fresh pty echoes");

        let guard = EchoOff::on(own).expect("on").expect("a terminal");
        let held = local_modes(&slave);
        assert!(!held.contains(LocalModes::ECHO));
        assert!(held.contains(LocalModes::ICANON));
        assert!(held.contains(LocalModes::ISIG));

        drop(guard);
        assert_eq!(local_modes(&slave), before);
    }

    #[test]
    fn typed_input_is_discarded_when_released() {
        let (master, slave) = pty();
        let own = rustix::io::fcntl_dupfd_cloexec(&slave, 3).expect("dup");
        let guard = EchoOff::on(own).expect("on").expect("a terminal");

        assert_eq!(rustix::io::write(&master, b"..\n").expect("write"), 3);
        // The line is in the slave's input queue once it is readable.
        let mut fds = [PollFd::new(&slave, PollFlags::IN)];
        let timeout = Timespec {
            tv_sec: 5,
            tv_nsec: 0,
        };
        assert_eq!(poll(&mut fds, Some(&timeout)).expect("poll"), 1);
        assert_eq!(
            rustix::io::ioctl_fionread(slave.as_fd()).expect("fionread"),
            3
        );

        drop(guard);
        let mut buf = [0u8; 8];
        let e = rustix::io::read(&slave, &mut buf).expect_err("nothing left to read");
        assert_eq!(io::Error::from(e).kind(), io::ErrorKind::WouldBlock);
    }

    #[test]
    fn a_pipe_is_not_a_terminal() {
        let (reader, _writer) = rustix::pipe::pipe().expect("pipe");
        assert!(EchoOff::on(reader).expect("on").is_none());
    }
}
