//! The PTY master's descriptor, its size and foreground group, and the wake-up the PTY writer and reader wait on.
//! Its public signatures name a descriptor type, because a PTY master is nothing else (as do `fdpass`'s, whose
//! packets carry descriptors).

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::Duration;

use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};

use rustix::io::Errno;

use super::child::retry_interrupted;
#[cfg(target_os = "linux")]
mod launch;
#[cfg(target_os = "linux")]
pub use launch::{attach_pty, pty_shell};

/// A wake-up that another thread's [`poll_writable_or_woken`] or
/// [`wait_readable_or_exit`](super::child::wait_readable_or_exit) waits on, backed by an `eventfd` (close-on-exec).
/// Once woken it stays woken until [`reset`](Self::reset): a wake before the wait is not lost, and every later wait
/// sees it at once.
#[cfg(target_os = "linux")]
#[derive(Debug)]
pub struct Waker(OwnedFd);

#[cfg(target_os = "linux")]
impl AsFd for Waker {
    /// The `eventfd`, for a wait to poll: readable once woken, until [`reset`](Self::reset).
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

#[cfg(target_os = "linux")]
impl Waker {
    /// A waker that has not been woken.
    ///
    /// # Errors
    /// The kernel refused the `eventfd` (for example, too many open files).
    pub fn new() -> io::Result<Self> {
        Ok(Self(eventfd(
            0,
            EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK,
        )?))
    }

    /// Wakes every wait, now and later. Idempotent, never blocks, safe from any thread.
    pub fn wake(&self) {
        loop {
            // Adding 1 to the counter makes the eventfd readable for good: nothing reads it.
            // EAGAIN (the counter is full) means it is already woken; nothing else can fail
            // for an 8-byte write to an eventfd we own.
            match rustix::io::write(&self.0, &1u64.to_ne_bytes()) {
                Err(Errno::INTR) => {}
                _ => return,
            }
        }
    }

    /// Takes every wake back: later waits block again until the next [`wake`](Self::wake). Never blocks. The
    /// reader resets its own waker once a wait saw it woken; the writer's is never reset.
    pub fn reset(&self) {
        let mut count = [0u8; 8];
        loop {
            // Reading the counter zeroes it. EAGAIN (it is zero) means there is nothing to take back; nothing
            // else can fail for an 8-byte read of an eventfd we own.
            match rustix::io::read(&self.0, &mut count) {
                Err(Errno::INTR) => {}
                _ => return,
            }
        }
    }

    /// True once [`wake`](Self::wake) has been called.
    #[cfg(test)]
    fn is_woken(&self) -> bool {
        matches!(
            super::child::wait_readable(&self.0, Some(Duration::ZERO)),
            Ok(true)
        )
    }
}

/// What a [`poll_writable_or_woken`] saw.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writable {
    /// The descriptor can be written (or hung up / errored, so a write reports it).
    Ready,
    /// The waker was woken; this wins over `Ready` when both hold.
    Woken,
    /// The timeout passed with neither.
    TimedOut,
}

/// Waits until `fd` is writable or `waker` has been woken, or `timeout` passes (`None` waits
/// forever). EINTR is retried with the remaining time.
///
/// # Errors
/// Any other `poll` failure.
#[cfg(target_os = "linux")]
pub fn poll_writable_or_woken(
    fd: impl AsFd,
    waker: &Waker,
    timeout: Option<Duration>,
) -> io::Result<Writable> {
    retry_interrupted(timeout, |ts| {
        let mut fds = [
            PollFd::new(&fd, PollFlags::OUT),
            PollFd::new(&waker.0, PollFlags::IN),
        ];
        poll(&mut fds, ts).map(|_| {
            if !fds[1].revents().is_empty() {
                Writable::Woken
            } else if !fds[0].revents().is_empty() {
                Writable::Ready
            } else {
                Writable::TimedOut
            }
        })
    })
}

/// The PTY's size in cells, `(cols, rows)` (`TIOCGWINSZ` on the master).
///
/// # Errors
/// The `ioctl` failed (for example, `master` is no terminal).
pub fn pty_size(master: BorrowedFd<'_>) -> io::Result<(u16, u16)> {
    let size = rustix::termios::tcgetwinsize(master)?;
    Ok((size.ws_col, size.ws_row))
}

/// The size of one cell in physical pixels, `(width, height)`, from the drawable size [`set_pty_size`] gave the PTY.
/// `None` when the PTY has none, or one that is no whole number of pixels per cell.
///
/// # Errors
/// The `ioctl` failed.
pub fn pty_cell_pixels(master: BorrowedFd<'_>) -> io::Result<Option<(u16, u16)>> {
    let size = rustix::termios::tcgetwinsize(master)?;
    let cell = |pixels: u16, cells: u16| {
        (pixels > 0 && pixels.checked_rem(cells) == Some(0)).then(|| pixels / cells)
    };
    Ok(cell(size.ws_xpixel, size.ws_col).zip(cell(size.ws_ypixel, size.ws_row)))
}

/// Sets the PTY's size in cells (`TIOCSWINSZ` on the master); the kernel sends `SIGWINCH` to the PTY's
/// foreground group when the size changes. The optional drawable size is in physical pixels,
/// width first. Both fields stay zero when unknown or either dimension exceeds the kernel's 16 bits.
///
/// # Errors
/// The `ioctl` failed.
pub fn set_pty_size(
    master: BorrowedFd<'_>,
    cols: u16,
    rows: u16,
    pixels: Option<(u32, u32)>,
) -> io::Result<()> {
    let (width, height) = pixels
        .and_then(|(w, h)| Some((u16::try_from(w).ok()?, u16::try_from(h).ok()?)))
        .unwrap_or_default();
    let size = rustix::termios::Winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: width,
        ws_ypixel: height,
    };
    Ok(rustix::termios::tcsetwinsize(master, size)?)
}

/// The PTY's foreground process group (`TIOCGPGRP` on the master): the job the shell runs, or the shell.
///
/// # Errors
/// The `ioctl` failed, or the PTY has no foreground group (`EOPNOTSUPP`: no session owns it yet).
pub fn pty_foreground_group(master: BorrowedFd<'_>) -> io::Result<u32> {
    let pgrp = rustix::termios::tcgetpgrp(master)?;
    u32::try_from(pgrp.as_raw_pid())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "negative process group"))
}

/// Duplicates the PTY master's file descriptor into an independently owned
/// one. The duplicate is close-on-exec, so subprocesses never inherit it.
///
/// `portable-pty` exposes its master only as a raw fd; this lets callers hold
/// their own handle (and poll it) without touching the original.
///
/// # Errors
/// The master reports no raw fd or a negative one, or `dup` fails.
#[allow(unsafe_code)]
pub fn dup_master_fd(master: &dyn portable_pty::MasterPty) -> io::Result<OwnedFd> {
    let raw = master
        .as_raw_fd()
        .ok_or_else(|| io::Error::other("pty master has no raw fd"))?;
    // `borrow_raw` panics on -1 and a negative number is no descriptor: refuse it before borrowing.
    if raw < 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "pty master reports a negative raw fd",
        ));
    }
    // SAFETY: `master` is borrowed for the whole call and (for portable-pty's
    // native master, which is what `as_raw_fd` is meant to describe; the trait
    // itself is safe to implement) owns `raw`, so the descriptor stays open
    // while it is duplicated; the borrow does not outlive this function, and
    // the result is a fresh duplicate that owns its own descriptor.
    let borrowed = unsafe { BorrowedFd::borrow_raw(raw) };
    Ok(rustix::io::fcntl_dupfd_cloexec(borrowed, 0)?)
}

#[cfg(test)]
mod tests {
    use super::super::child::set_nonblocking;
    use super::*;
    use rustix::fs::OFlags;
    use std::fs::File;
    use std::io::{Read, Write};
    use std::time::Instant;

    #[cfg(target_os = "linux")]
    /// A pipe whose write end is non-blocking and full: writing more would block.
    fn full_pipe() -> (OwnedFd, File) {
        let (r, w) = rustix::pipe::pipe().unwrap();
        set_nonblocking(&w).unwrap();
        let mut w = File::from(w);
        let chunk = [0u8; 4096];
        loop {
            match w.write(&chunk) {
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return (r, w),
                Err(e) => panic!("filling the pipe: {e}"),
            }
        }
    }

    #[test]
    fn set_nonblocking_makes_an_empty_read_would_block() {
        let (r, _w) = rustix::pipe::pipe().unwrap();
        set_nonblocking(&r).unwrap();
        assert!(
            rustix::fs::fcntl_getfl(&r)
                .unwrap()
                .contains(OFlags::NONBLOCK)
        );
        let err = File::from(r).read(&mut [0u8; 1]).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn poll_writable_or_woken_reports_writable() {
        let (_r, w) = rustix::pipe::pipe().unwrap();
        let waker = Waker::new().unwrap();
        assert!(!waker.is_woken());
        assert_eq!(
            poll_writable_or_woken(&w, &waker, Some(Duration::ZERO)).unwrap(),
            Writable::Ready
        );
        assert_eq!(
            poll_writable_or_woken(&w, &waker, None).unwrap(),
            Writable::Ready
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn poll_writable_or_woken_times_out_on_a_full_pipe() {
        let (_r, w) = full_pipe();
        let waker = Waker::new().unwrap();
        assert_eq!(
            poll_writable_or_woken(&w, &waker, Some(Duration::ZERO)).unwrap(),
            Writable::TimedOut
        );
        let start = Instant::now();
        assert_eq!(
            poll_writable_or_woken(&w, &waker, Some(Duration::from_millis(20))).unwrap(),
            Writable::TimedOut
        );
        assert!(start.elapsed() >= Duration::from_millis(20));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn poll_writable_or_woken_reports_a_wake_from_another_thread() {
        let (_r, w) = full_pipe();
        let waker = std::sync::Arc::new(Waker::new().unwrap());
        let waking = std::thread::spawn({
            let waker = std::sync::Arc::clone(&waker);
            move || waker.wake()
        });
        // The wake comes before or during the wait; the timeout only bounds a lost wake.
        assert_eq!(
            poll_writable_or_woken(&w, &waker, Some(Duration::from_secs(10))).unwrap(),
            Writable::Woken
        );
        waking.join().unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_wake_before_the_wait_is_not_lost_and_stays() {
        let (_r, w) = full_pipe();
        let waker = Waker::new().unwrap();
        waker.wake();
        waker.wake(); // idempotent
        assert!(waker.is_woken());
        for _ in 0..2 {
            assert_eq!(
                poll_writable_or_woken(&w, &waker, Some(Duration::ZERO)).unwrap(),
                Writable::Woken
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn woken_wins_over_writable() {
        let (_r, w) = rustix::pipe::pipe().unwrap();
        let waker = Waker::new().unwrap();
        waker.wake();
        assert_eq!(
            poll_writable_or_woken(&w, &waker, Some(Duration::ZERO)).unwrap(),
            Writable::Woken
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_reset_waker_waits_again_until_the_next_wake() {
        use crate::unix::child::{ProcessHandle, Ready, wait_readable_or_exit};
        let (r, w) = rustix::pipe::pipe().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pidfd = ProcessHandle::open(child.id()).unwrap();
        let waker = Waker::new().unwrap();
        let poll = |timeout| wait_readable_or_exit(&r, &pidfd, Some(&waker), timeout).unwrap();
        let ready = |readable, exited, woken| Ready {
            readable,
            exited,
            woken,
        };
        assert_eq!(poll(Some(Duration::ZERO)), Ready::default());
        waker.reset(); // nothing to take back
        waker.wake();
        assert_eq!(poll(None), ready(false, false, true));
        assert_eq!(
            poll(Some(Duration::ZERO)),
            ready(false, false, true),
            "it stays"
        );
        waker.reset();
        assert_eq!(poll(Some(Duration::ZERO)), Ready::default());
        File::from(w).write_all(b"x").unwrap();
        assert_eq!(poll(None), ready(true, false, false));
        waker.wake();
        assert_eq!(poll(None), ready(true, false, true), "both are reported");
        waker.reset();
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(
            poll(Some(Duration::from_secs(10))),
            ready(true, true, false)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_waker_is_close_on_exec() {
        let waker = Waker::new().unwrap();
        let flags = rustix::io::fcntl_getfd(&waker.0).unwrap();
        assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
    }

    #[test]
    fn dup_master_fd_is_independent() {
        use portable_pty::{PtySize, native_pty_system};
        use std::io::Read;
        use std::os::fd::AsRawFd;
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let master_raw = pair.master.as_raw_fd().unwrap();
        let dup = dup_master_fd(&*pair.master).unwrap();
        assert_ne!(dup.as_raw_fd(), master_raw);
        let flags = rustix::io::fcntl_getfd(&dup).unwrap();
        assert!(flags.contains(rustix::io::FdFlags::CLOEXEC));
        // The line discipline echoes input back out of the master; it is
        // readable through the duplicate even after the original is dropped.
        let mut writer = pair.master.take_writer().unwrap();
        drop(pair.master);
        writer.write_all(b"x").unwrap();
        let mut buf = [0u8; 1];
        File::from(dup).read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"x");
    }

    /// A PTY of 80x24 running `sh`: the master, our own copy of its descriptor, and the shell.
    fn pty_with_shell() -> (
        Box<dyn portable_pty::MasterPty + Send>,
        OwnedFd,
        Box<dyn portable_pty::Child + Send + Sync>,
    ) {
        use portable_pty::{CommandBuilder, PtySize, native_pty_system};
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .unwrap();
        let shell = pair.slave.spawn_command(CommandBuilder::new("sh")).unwrap();
        let fd = dup_master_fd(&*pair.master).unwrap();
        (pair.master, fd, shell)
    }

    #[test]
    fn pty_size_round_trips() {
        let (_master, fd, mut shell) = pty_with_shell();
        assert_eq!(pty_size(fd.as_fd()).unwrap(), (80, 24));
        for (pixels, expected) in [
            (Some((900, 540)), (900, 540)),
            (Some((65_535, 1)), (65_535, 1)),
            (Some((65_536, 1)), (0, 0)),
            (Some((1, 65_536)), (0, 0)),
            (None, (0, 0)),
        ] {
            set_pty_size(fd.as_fd(), 100, 30, pixels).unwrap();
            assert_eq!(pty_size(fd.as_fd()).unwrap(), (100, 30));
            let size = rustix::termios::tcgetwinsize(fd.as_fd()).unwrap();
            assert_eq!((size.ws_xpixel, size.ws_ypixel), expected);
        }
        shell.kill().unwrap();
        shell.wait().unwrap();
    }

    #[test]
    fn cell_pixels_come_back_from_the_drawable_size() {
        let (_master, fd, mut shell) = pty_with_shell();
        for (cols, rows, pixels, cell) in [
            (100, 30, Some((900, 540)), Some((9, 18))),
            (100, 30, None, None),
            (100, 30, Some((905, 540)), None),
            (100, 30, Some((900, 541)), None),
            (0, 0, Some((900, 540)), None),
        ] {
            set_pty_size(fd.as_fd(), cols, rows, pixels).unwrap();
            assert_eq!(
                pty_cell_pixels(fd.as_fd()).unwrap(),
                cell,
                "{cols}x{rows} {pixels:?}"
            );
        }
        shell.kill().unwrap();
        shell.wait().unwrap();
    }

    #[test]
    fn the_foreground_group_is_the_shells() {
        let (_master, fd, mut shell) = pty_with_shell();
        let pid = shell.process_id().unwrap();
        // The shell leads its session and its group; an interactive one may set its group again, so the
        // answer is polled for a short while.
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let got = pty_foreground_group(fd.as_fd());
            if matches!(got, Ok(p) if p == pid) {
                break;
            }
            assert!(Instant::now() < deadline, "{got:?}, the shell is {pid}");
            std::thread::sleep(Duration::from_millis(10));
        }
        shell.kill().unwrap();
        shell.wait().unwrap();
    }

    /// A master that only answers `as_raw_fd`: what a test needs to hand `dup_master_fd` a descriptor it cannot trust.
    struct FakeMaster(Option<i32>);

    impl portable_pty::MasterPty for FakeMaster {
        fn resize(&self, _: portable_pty::PtySize) -> Result<(), anyhow::Error> {
            Err(anyhow::anyhow!("a fake master"))
        }
        fn get_size(&self) -> Result<portable_pty::PtySize, anyhow::Error> {
            Err(anyhow::anyhow!("a fake master"))
        }
        fn try_clone_reader(&self) -> Result<Box<dyn Read + Send>, anyhow::Error> {
            Err(anyhow::anyhow!("a fake master"))
        }
        fn take_writer(&self) -> Result<Box<dyn Write + Send>, anyhow::Error> {
            Err(anyhow::anyhow!("a fake master"))
        }
        fn process_group_leader(&self) -> Option<i32> {
            None
        }
        fn as_raw_fd(&self) -> Option<i32> {
            self.0
        }
        fn tty_name(&self) -> Option<std::path::PathBuf> {
            None
        }
    }

    #[test]
    fn a_negative_master_fd_is_refused() {
        let err = dup_master_fd(&FakeMaster(Some(-1))).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_master_without_a_raw_fd_is_refused_with_its_own_error() {
        let err = dup_master_fd(&FakeMaster(None)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Other);
        assert!(err.to_string().contains("no raw fd"));
    }
}
