//! Taking over a terminal a crashed server left (ADR-0037, fallback step 3, "Processes only"): its program runs
//! on a PTY another server opened, which the keeper held, and the keeper hands over a copy of the master and a
//! pidfd. The terminal runs on the same reader, writer and kill as a spawned one ([`TerminalHandle::start`]);
//! only its start and its exit code differ:
//! - its emulator starts blank at the PTY's size, and its program is sent `SIGWINCH` once the reader runs, so a
//!   full-screen program redraws into it;
//! - its program is not this server's child, so its exit code comes from the keeper, which reaps it. After the end
//!   of its output the reader waits up to [`EXIT_CODE_WAIT`] for it, then reports `None` (decision 5 of the
//!   keeper plan).

use std::os::fd::AsFd;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError};
use jetty_core::TerminalId;
use jetty_platform::{ProcessHandle, Signal, pty_size, set_pty_size, signal_group};
use jetty_term::ports::{AdoptSpec, EmulatorSettings, PtyError, TerminalSink};

use crate::io::{Started, TerminalHandle, io_err};

/// How long the reader of a terminal taken over waits, after the end of its output, for the keeper to report the
/// program's exit code before it reports `None`.
pub const EXIT_CODE_WAIT: Duration = Duration::from_secs(2);

/// The size a PTY that reports none is given (cols, rows).
const UNSIZED: (u16, u16) = (80, 24);

impl TerminalHandle {
    /// Takes over terminal `id` (see the module docs): starts its threads on `spec.master`, then asks the PTY's
    /// foreground group to redraw.
    ///
    /// # Errors
    /// The PTY's size could not be read, or the start failed ([`TerminalHandle::start`]). The program is left
    /// running.
    pub fn adopt(
        id: TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Self, PtyError> {
        let AdoptSpec {
            master,
            pidfd,
            pid,
            scrollback,
            kitty_keyboard,
            exit,
        } = spec;
        let (cols, rows) = match pty_size(master.as_fd()) {
            Ok((cols, rows)) if cols > 0 && rows > 0 => (cols, rows),
            Ok(_) => {
                let (cols, rows) = UNSIZED;
                set_pty_size(master.as_fd(), cols, rows)
                    .map_err(|e| io_err(id, "size the pty", e))?;
                (cols, rows)
            }
            Err(e) => return Err(io_err(id, "read the pty size", e)),
        };
        let started = Started {
            master,
            pidfd: ProcessHandle::from_owned(pidfd),
            pid,
            cols,
            rows,
            emulator: EmulatorSettings {
                scrollback,
                kitty_keyboard,
            },
            exit_code: Box::new(move || keeper_code(id, &exit)),
        };
        let handle = Self::start(id, started, sink)?;
        handle.redraw(id);
        Ok(handle)
    }

    /// Sends `SIGWINCH` to the PTY's foreground group: the screen is blank, and a full-screen program redraws on
    /// it. A failure (the program already gone, no foreground group) is only logged: the terminal works without.
    fn redraw(&self, id: TerminalId) {
        let sent = self
            .foreground_group()
            .and_then(|group| signal_group(group, Signal::Winch));
        if let Err(e) = sent {
            tracing::debug!(terminal = id.get(), error = %e, "could not ask the program to redraw");
        }
    }
}

/// The exit code the keeper reports for terminal `id`'s program: waits up to [`EXIT_CODE_WAIT`]; `None` if none
/// came by then or the keeper is gone.
fn keeper_code(id: TerminalId, exit: &Receiver<Option<i32>>) -> Option<i32> {
    match exit.recv_timeout(EXIT_CODE_WAIT) {
        Ok(code) => code,
        Err(RecvTimeoutError::Timeout) => {
            tracing::debug!(
                terminal = id.get(),
                "the keeper reported no exit code in time"
            );
            None
        }
        Err(RecvTimeoutError::Disconnected) => None,
    }
}
