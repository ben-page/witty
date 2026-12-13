//! The PTY master's descriptor, its size and foreground group, and the wake-up the PTY writer and reader wait on.
//! Its public signatures name a descriptor type, because a PTY master is nothing else (as do `fdpass`'s, whose
//! packets carry descriptors).

use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::Duration;

use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::fs::OFlags;
use rustix::io::Errno;

use super::child::retry_interrupted;
#[cfg(target_os = "linux")]
use super::child::{ProcessHandle, Ready};

/// A wake-up that another thread's [`poll_writable_or_woken`] or [`poll_readable_exit_or_woken`] waits on,
/// backed by an `eventfd` (close-on-exec). Once woken it stays woken until [`reset`](Self::reset): a wake before
/// the wait is not lost, and every later wait sees it at once.
#[cfg(target_os = "linux")]
#[derive(Debug)]
pub struct Waker(OwnedFd);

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

/// What a [`poll_readable_exit_or_woken`] saw.
#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readable {
    /// The reader can be read (or hung up / errored, so a read reports it), the process has exited, or both.
    Ready(Ready),
    /// The waker was woken; this wins over `Ready` when both hold.
    Woken,
    /// The timeout passed with none of them.
    TimedOut,
}

/// Waits until `reader` is readable, `child` has exited or `waker` has been woken, or `timeout` passes (`None`
/// waits forever): [`wait_readable_or_exit`](super::child::wait_readable_or_exit) that another thread can
/// interrupt. EINTR is retried with the remaining time. A wake stays until [`Waker::reset`].
///
/// # Errors
/// Any other `poll` failure.
#[cfg(target_os = "linux")]
pub fn poll_readable_exit_or_woken(
    reader: impl AsFd,
    child: &ProcessHandle,
    waker: &Waker,
    timeout: Option<Duration>,
) -> io::Result<Readable> {
    retry_interrupted(timeout, |ts| {
        let mut fds = [
            PollFd::new(&reader, PollFlags::IN),
            PollFd::new(&child.0, PollFlags::IN),
            PollFd::new(&waker.0, PollFlags::IN),
        ];
        poll(&mut fds, ts).map(|_| {
            let ready = Ready {
                readable: !fds[0].revents().is_empty(),
                exited: !fds[1].revents().is_empty(),
            };
            if !fds[2].revents().is_empty() {
                Readable::Woken
            } else if ready.readable || ready.exited {
                Readable::Ready(ready)
            } else {
                Readable::TimedOut
            }
        })
    })
}

/// Sets `O_NONBLOCK` on `fd`'s open file description, so every descriptor duplicated from it
/// (or it from) becomes non-blocking too.
///
/// # Errors
/// Reading or setting the file status flags failed.
pub fn set_nonblocking(fd: impl AsFd) -> io::Result<()> {
    let flags = rustix::fs::fcntl_getfl(&fd)?;
    Ok(rustix::fs::fcntl_setfl(&fd, flags | OFlags::NONBLOCK)?)
}

/// The PTY's size in cells, `(cols, rows)` (`TIOCGWINSZ` on the master).
///
/// # Errors
/// The `ioctl` failed (for example, `master` is no terminal).
pub fn pty_size(master: BorrowedFd<'_>) -> io::Result<(u16, u16)> {
    let size = rustix::termios::tcgetwinsize(master)?;
    Ok((size.ws_col, size.ws_row))
}

/// Sets the PTY's size in cells (`TIOCSWINSZ` on the master); the kernel sends `SIGWINCH` to the PTY's
/// foreground group when the size changes. The pixel size is left at zero.
///
/// # Errors
/// The `ioctl` failed.
pub fn set_pty_size(master: BorrowedFd<'_>, cols: u16, rows: u16) -> io::Result<()> {
    let size = rustix::termios::Winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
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
    use super::*;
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
        let (r, w) = rustix::pipe::pipe().unwrap();
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pidfd = ProcessHandle::open(child.id()).unwrap();
        let waker = Waker::new().unwrap();
        let poll = |timeout| poll_readable_exit_or_woken(&r, &pidfd, &waker, timeout).unwrap();
        assert_eq!(poll(Some(Duration::ZERO)), Readable::TimedOut);
        waker.reset(); // nothing to take back
        waker.wake();
        assert_eq!(poll(None), Readable::Woken);
        assert_eq!(poll(Some(Duration::ZERO)), Readable::Woken, "it stays");
        waker.reset();
        assert_eq!(poll(Some(Duration::ZERO)), Readable::TimedOut);
        File::from(w).write_all(b"x").unwrap();
        let readable = Ready {
            readable: true,
            exited: false,
        };
        assert_eq!(poll(None), Readable::Ready(readable));
        waker.wake();
        assert_eq!(poll(None), Readable::Woken, "woken wins over readable");
        waker.reset();
        child.kill().unwrap();
        child.wait().unwrap();
        let both = Ready {
            readable: true,
            exited: true,
        };
        assert_eq!(poll(Some(Duration::from_secs(10))), Readable::Ready(both));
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
        set_pty_size(fd.as_fd(), 100, 30).unwrap();
        assert_eq!(pty_size(fd.as_fd()).unwrap(), (100, 30));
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
