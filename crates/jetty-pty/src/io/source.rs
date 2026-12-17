use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use jetty_platform::{ProcessHandle, Waker, wait_readable, wait_readable_or_exit};

use crate::feed::{Front, Source, Wait};

/// How long to wait for late output once the child has exited and the PTY
/// reads empty: the kernel moves PTY data to the master asynchronously.
const EXIT_RECHECK: Duration = Duration::from_millis(50);

/// The non-blocking PTY master, the child's pidfd and the reader's waker.
/// Readiness comes from `poll`; a read after a raced readiness reports
/// `WouldBlock`, which ends the batch, not the stream (`Feeder::batch`).
pub(super) struct PtySource<'a> {
    pub(super) pid: u32,
    pub(super) pty: &'a File,
    pub(super) child: &'a ProcessHandle,
    pub(super) waker: &'a Waker,
}

impl Source for PtySource<'_> {
    fn front(&mut self) -> Option<Front> {
        let pid = jetty_platform::pty_foreground_group(self.pty.as_fd())
            .ok()
            .filter(|&pid| pid > 0)?;
        Some(Front {
            pid,
            shell: pid == self.pid,
        })
    }

    fn is_elsewhere(&mut self, pid: u32) -> bool {
        jetty_platform::process_is_elsewhere(pid)
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        io::Read::read(&mut &*self.pty, buf)
    }

    fn ready(&mut self) -> bool {
        matches!(wait_readable(self.pty, Some(Duration::ZERO)), Ok(true))
    }

    fn wait(&mut self, timeout: Option<Duration>) -> Wait {
        // `wait_readable_or_exit` retries EINTR with the remaining time.
        match wait_readable_or_exit(self.pty, self.child, Some(self.waker), timeout) {
            // A wake wins over data and exit: the gate is checked first.
            Ok(r) if r.woken => {
                // Taken back before the gate is checked, so a pause that wakes after this is seen there or
                // wakes the next wait.
                self.waker.reset();
                Wait::Woken
            }
            Ok(r) if r.readable || r.exited => Wait::Ready {
                pty: r.readable,
                child: r.exited,
            },
            Ok(_) => Wait::TimedOut,
            Err(e) => Wait::Failed(e),
        }
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn recheck(&mut self) -> bool {
        matches!(wait_readable(self.pty, Some(EXIT_RECHECK)), Ok(true))
    }
}
