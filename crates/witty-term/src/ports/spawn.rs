//! The spawn-side contract: specs, errors and the traits the server uses.

#[cfg(unix)]
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::Instant;

#[cfg(unix)]
use crossbeam_channel::Receiver;
use witty_core::{ForegroundCommand, TerminalId};

use super::SharedTerm;
use crate::{TermEvent, TermState};

/// How a terminal's emulator behaves, as opposed to how its process starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmulatorSettings {
    /// Scrollback lines kept by the emulator.
    pub scrollback: usize,
    /// Whether the terminal speaks the kitty keyboard protocol (the `[keyboard]`
    /// setting). `Default` is on, like the setting; the server's specs set it
    /// from its config.
    pub kitty_keyboard: bool,
    /// Start in grapheme clustering mode (2027), also restored by a full reset.
    pub grapheme_clustering: bool,
    /// The server-selected color scheme before the first byte is parsed.
    pub colors: Option<crate::TerminalColors>,
}

impl Default for EmulatorSettings {
    fn default() -> Self {
        Self {
            scrollback: 0,
            kitty_keyboard: true,
            grapheme_clustering: false,
            colors: None,
        }
    }
}

/// What to start in a new terminal.
///
/// The child's environment is the server's, less the variables that name an
/// outer terminal and the one-shot ones, plus `env`, plus `TERM`, `COLORTERM`,
/// `TERM_PROGRAM=witty` and `TERM_PROGRAM_VERSION`, which `env` cannot override
/// (ADR-0030).
#[derive(Clone, Debug, Default)]
pub struct SpawnSpec {
    /// Program and arguments. Must not be empty.
    pub shell: Vec<String>,
    /// Working directory: the user's home folder if `None`. A folder that is
    /// missing or not a directory is a [`PtyError::NotAFolder`], before the PTY
    /// is opened.
    pub cwd: Option<String>,
    /// Readable when the server abandons this launch, even in a child
    /// waiting for its folder. Check before exec.
    #[cfg(unix)]
    pub cancelled: Option<Arc<OwnedFd>>,
    /// Initial width in cells.
    pub cols: u16,
    /// Initial height in cells.
    pub rows: u16,
    /// The emulator's settings.
    pub emulator: EmulatorSettings,
    /// Environment variables for the child, applied over the server's (a name
    /// listed here survives the removals).
    pub env: Vec<(String, String)>,
}

/// What a server takes over (ADR-0037): a terminal whose program and PTY another server started, which the keeper
/// held, after that server crashed or while it hands itself over to a newer build. The terminal starts at the PTY's
/// size, with `screen` or blank.
#[cfg(unix)]
#[derive(Debug)]
pub struct AdoptSpec {
    /// A copy of the PTY master.
    pub master: OwnedFd,
    /// A pidfd on the program: the kill and the exit go through it, so a recycled pid is never signalled.
    pub pidfd: OwnedFd,
    /// The program's pid: the terminal's [`TerminalIo::shell_pid`].
    pub pid: u32,
    /// Settings for the emulator that takes over the PTY.
    pub emulator: EmulatorSettings,
    /// The program's exit code, from the keeper: its parent died with the old server, so only the keeper reaps
    /// it. `None` for a program a signal ended; disconnected without a code when the keeper is gone.
    pub exit: Receiver<Option<i32>>,
    /// The terminal starts paused: its reader reads nothing until [`TerminalIo::resume`], so a server taking over
    /// from one that still runs never reads the PTY while the other may.
    pub paused: bool,
    /// The screen the old server handed over: its `TermState::state_as_vt`, for an emulator built with this
    /// spec's emulator settings at the PTY's size. `None` starts it blank, and its program is
    /// asked to redraw (`SIGWINCH`); with a screen it is not.
    pub screen: Option<Vec<u8>>,
    /// The time a screen handed over is parsed at: a synchronized update it begins holds the frame from here. The
    /// caller's reading of the clock; unused without a screen.
    pub now: Instant,
}

/// Errors from starting or controlling a terminal's PTY.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PtyError {
    /// `SpawnSpec::shell` was empty.
    #[error("terminal {}: empty shell command", id.get())]
    EmptyShell {
        /// The terminal being spawned.
        id: TerminalId,
    },
    /// `SpawnSpec::cwd` names a folder that is missing or is not a directory.
    #[error("terminal {}: {} is not a folder", id.get(), path.display())]
    NotAFolder {
        /// The terminal being spawned.
        id: TerminalId,
        /// The path asked for.
        path: std::path::PathBuf,
    },
    /// A PTY operation failed.
    #[error("terminal {}: {op} failed: {message}", id.get())]
    Pty {
        /// The terminal concerned.
        id: TerminalId,
        /// What was being attempted.
        op: &'static str,
        /// The underlying error, rendered.
        message: String,
    },
    /// An OS I/O operation failed.
    #[error("terminal {}: {op} failed", id.get())]
    Io {
        /// The terminal concerned.
        id: TerminalId,
        /// What was being attempted.
        op: &'static str,
        /// The underlying error.
        #[source]
        source: std::io::Error,
    },
}

/// Receives notifications from a terminal's reader thread.
///
/// Calls for one terminal are serialised (one at a time, `exited` once and
/// last). The PTY implementation calls from the terminal's reader thread,
/// holding no terminal lock; an implementation may hold its own lock during a
/// call (the scripted terminals do), so a sink must not call back into that
/// terminal (`kill`, `exit`, `output`). Implementations must not block for
/// long (they stall PTY draining) and must not call back into the terminal's
/// [`TerminalIo::write`] synchronously on a path that could wait on the
/// reader.
///
/// Ordering: `exited` is called exactly once per terminal, after the last
/// `damaged` / `events` call for it.
pub trait TerminalSink: Send + Sync {
    /// The terminal's screen changed. Called at most once per batch of PTY
    /// output (up to 1 MiB) and after a synchronized-update flush; the sink is
    /// expected to coalesce.
    fn damaged(&self, t: TerminalId);
    /// The events of one batch of PTY output: title or title reset, working
    /// directory, bell, shell marks, program status reports and notifications,
    /// within the bounds of a [`crate::EventBatch`] and in the byte order
    /// of what caused them. Never empty. Query replies are not events: the
    /// reader writes them to the PTY.
    fn events(&self, t: TerminalId, ev: Vec<TermEvent>);
    /// The child exited and its output is fully drained. `None` if it was
    /// terminated by a signal (or its status could not be read).
    fn exited(&self, t: TerminalId, code: Option<i32>);
}

/// A running terminal: shared emulator state plus control of its PTY.
///
/// All methods may be called from any thread.
pub trait TerminalIo: Send + Sync {
    /// Hand the latest base scheme to the reader without waiting for the
    /// emulator lock. A terminal without a reader may ignore it.
    fn set_colors(&self, _colors: crate::TerminalColors) {}

    /// The emulator state, locked by the reader thread while it feeds output.
    /// Read the rules on [`SharedTerm`] before locking it.
    fn shared(&self) -> &SharedTerm;
    /// Queues `bytes` for the PTY. Never blocks the caller; the terminal's
    /// writer thread performs the (possibly blocking) write. Dropped silently
    /// if the terminal has ended.
    fn write(&self, bytes: Vec<u8>);
    /// Resizes `state` and the PTY, in that order. `state` is this terminal's own, locked by the caller for
    /// the whole call, so the program's redraw (its SIGWINCH reply) is parsed at the new size. An
    /// implementation must not lock the terminal itself: the caller holds the lock.
    ///
    /// # Errors
    /// The PTY resize failed.
    fn resize(&self, state: &mut TermState, cols: u16, rows: u16) -> Result<(), PtyError>;
    /// True when the shell itself (not a child it launched) owns the
    /// foreground process group of the terminal.
    fn foreground_is_shell(&self) -> bool;
    /// The pid of the terminal's foreground process group leader: the shell
    /// itself, or the program it launched. `None` once the child has exited
    /// or the OS does not say. Cheap (a pidfd exit check plus one ioctl, no file read); does
    /// not block on the terminal.
    fn foreground_pid(&self) -> Option<u32>;
    /// The pid of the process the terminal started (the shell, or the
    /// launched program). Stored at spawn: no system call. The shell owns the
    /// foreground when [`foreground_pid`](Self::foreground_pid) equals it.
    fn shell_pid(&self) -> u32;
    /// Whether the process this terminal started is now a program that is not a shell: one that replaced it
    /// (`exec`), which keeps its pid. False once the process has exited, or when the OS does not say. One small
    /// `/proc` read; does not block. The default is `false`.
    fn shell_replaced(&self) -> bool {
        false
    }
    /// The name and arguments of process `pid`, which [`foreground_pid`](Self::foreground_pid) gave just before, and
    /// whether its standard input is this terminal. `None` when its name isn't `wanted`, once the process this terminal
    /// started has exited, or when the OS does not say. A shell starts a program in two steps, so just after the start
    /// the name can still be the shell's.
    ///
    /// Costs a pidfd exit check and one small `/proc` read, of the name, which waits for nothing the process does. Only
    /// a wanted name costs more: two more reads, one look at the standard input and a copy of the arguments. **That
    /// can block**: the arguments are in the process's own memory, so the read waits while the process changes its
    /// memory map or that memory comes from disk, with no limit. So want only the few small programs you know, and ask
    /// when the foreground changed, not on every poll.
    ///
    /// An argument can hold a password: never log one. The default is `None`. A wrapper must forward this call, or its
    /// terminal is never named after an ssh host or a database, and a prompt there counts as work while it waits.
    fn foreground_command(
        &self,
        _pid: u32,
        _wanted: &dyn Fn(&str) -> bool,
    ) -> Option<ForegroundCommand> {
        None
    }
    /// The shell's current working folder as the OS reports it, for when the
    /// shell does not report it itself (OSC 7). `None` if unknown: the
    /// process has exited, the OS does not say, or the path is not UTF-8.
    /// Cheap (a few system calls); does not block on the terminal.
    fn cwd(&self) -> Option<String>;
    /// Whether the path [`cwd`](Self::cwd) gives, read in this process, names that same folder with no symlink on the
    /// way. False when that is not known, as once the process has exited. Cheap; does not block. The default is
    /// `false`.
    ///
    /// One limit: for a folder whose mount was lazily unmounted or mounted over, the path may name another folder or
    /// none, and this may still say true.
    fn cwd_is_canonical(&self) -> bool {
        false
    }
    /// Asks the terminal's reader to stop once it has parsed the batch in flight, and returns at once: from the
    /// park on, nothing reads the PTY, and what the program writes waits in the kernel's PTY buffer until
    /// [`resume`](Self::resume). Input is still written. [`await_pause`](Self::await_pause) waits for the park, so a
    /// caller pausing many terminals asks them all first, then waits for each against one deadline. The default, for
    /// a terminal with no reader thread of its own (a scripted one), does nothing.
    fn begin_pause(&self) {}
    /// Waits, until `deadline`, for the reader asked to stop by [`begin_pause`](Self::begin_pause) to park; returns
    /// at once when it is parked already or has ended. Never call it while holding the terminal's lock
    /// ([`SharedTerm`]): a reader mid-batch takes that lock before it parks, so it cannot park, and the wait fails
    /// at the deadline. The default, for a terminal with no reader thread of its own (a scripted one), is `Ok(())`.
    ///
    /// # Errors
    /// The reader did not park by `deadline`: the request is taken back, and the terminal is left running, as it was.
    fn await_pause(&self, deadline: Instant) -> Result<(), PtyError> {
        let _ = deadline;
        Ok(())
    }
    /// Lets a paused reader read again; what waited in the PTY buffer is read then, once. Does nothing for a
    /// terminal not paused. Dropping a paused terminal resumes it too: it ends as any terminal does.
    fn resume(&self) {}
    /// Whether input given to [`write`](Self::write) has not reached the PTY yet: queued for the writer, or in a
    /// write that waits for the program to read (the tty's input queue is full). What the PTY took waits there for
    /// the program and outlives this process; this does not, so a server that exits first loses it. Cheap (one
    /// atomic load); does not block on the terminal. The default, for a terminal with no writer of its own, is
    /// `false`.
    fn input_waiting(&self) -> bool {
        false
    }
    /// Asks the child to terminate: sends SIGHUP now and, if it has not exited
    /// 2 s later, SIGKILL (via a pidfd, so a reaped child is never signalled).
    /// Idempotent and harmless after the child has exited. `exited` is
    /// reported by the reader once the child is gone.
    fn kill(&self);
    /// Close-on-exec copies of the PTY master and of a handle on the
    /// terminal's process (a pidfd), for the keeper to hold (ADR-0037): the
    /// caller owns them. Cheap (two `fcntl` calls); does not block on the
    /// terminal. A wrapper must forward this call to keep its terminal
    /// protected against a server crash.
    ///
    /// # Errors
    /// A terminal with no PTY or process of its own, such as a scripted one,
    /// returns [`std::io::ErrorKind::Unsupported`]. Otherwise the error is
    /// from the failed copy (for example, too many open files). The terminal
    /// keeps running without the keeper's protection.
    #[cfg(unix)]
    fn keeper_fds(&self) -> std::io::Result<(OwnedFd, OwnedFd)>;
}

/// Creates terminals. The server holds an `Arc<dyn TerminalSpawner>`.
pub trait TerminalSpawner: Send + Sync {
    /// Starts `spec.shell` in a new PTY and its reader and writer threads.
    /// `sink` is notified from the reader thread.
    ///
    /// # Errors
    /// The PTY could not be opened or the program could not be started.
    fn spawn(
        &self,
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError>;

    /// Takes over terminal `id` (ADR-0037): starts its reader and writer threads on `spec.master`, with an
    /// emulator at the PTY's size holding `spec.screen`, or blank, when it then asks its program to redraw
    /// (`SIGWINCH` to the PTY's foreground group). With `spec.paused` the reader reads nothing until
    /// [`TerminalIo::resume`].
    /// The terminal works as a spawned one does, except that its exit code is the one `spec.exit` brings: after the
    /// end of its output the reader waits a bounded time for it, then reports `None`. `sink` is notified from
    /// the reader thread, `exited` once and last.
    /// A wrapper must forward this call for the server to recover an orphan.
    ///
    /// # Errors
    /// The terminal could not be started on the PTY (a copy of a descriptor or a thread could not be had).
    /// A spawner that cannot take over a terminal returns [`PtyError::Io`] of kind
    /// [`Unsupported`](std::io::ErrorKind::Unsupported). The program is left running. The caller decides its end.
    #[cfg(unix)]
    fn adopt(
        &self,
        id: TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError>;
}
