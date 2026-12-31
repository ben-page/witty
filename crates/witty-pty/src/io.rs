//! The PTY-backed [`TerminalIo`]: spawning, the reader/parser thread and the
//! writer thread. A terminal taken over after a crash (`adopt`) runs on the
//! same threads; only its start and where its exit code comes from differ.
//!
//! Threads per terminal:
//! - `witty-pty-read-<id>` polls the master, then reads output in batches of
//!   up to 1 MiB, parsing each read under the emulator lock before the next
//!   read, and notifies the sink once per batch (`feed`). It never writes to
//!   the PTY (a write can block on a full input buffer while the program waits
//!   for us to drain its output: deadlock). Between batches it passes its
//!   pause gate (`gate`): [`TerminalIo::begin_pause`] parks it there, waking
//!   its wait on the master with its own waker, [`TerminalIo::await_pause`]
//!   waits for the park, and dropping the handle resumes it.
//! - `witty-pty-write-<id>` drains an unbounded channel into the PTY. When a
//!   write would block (the program is not reading its input), it waits for the
//!   master to become writable or for its waker. The handle's drop wakes it
//!   (after `kill`), and so does the reader once it has reported `exited`: a
//!   program that never reads, with its slave held open by a process that
//!   outlived the shell, would otherwise keep the writer, its fd and the PTY for
//!   the server's lifetime. Woken while a write waits, the writer drops the rest
//!   of its queue and ends; otherwise it ends when the channel closes or a write
//!   fails. What it has not written yet (input queued or in a waiting write, and
//!   replies) is what [`TerminalIo::input_waiting`] reports.
//!
//! The master is non-blocking (`O_NONBLOCK` belongs to the open file
//! description, which the master and both threads' duplicates share). The
//! reader reads only after `poll` says output is readable; a read after a raced
//! readiness reports `WouldBlock`, which ends the batch and goes back to
//! waiting.
//!
//! A panic on either thread ends only that thread (Rust isolates thread
//! panics); the process is not affected. The reader's body runs under
//! `catch_unwind`: if it panics, the child is killed, its exit code is still
//! asked for, and `exited` is still reported exactly once.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::Mutex;
use portable_pty::{Child, PtySize, native_pty_system};
use witty_core::{ForegroundCommand, TerminalId};
use witty_platform::{
    ProcessHandle, ProcessScopes, ScopeLabel, Signal, Waker, Writable, dup_master_fd,
    foreground_command, poll_writable_or_woken, proc_cwd, process_name, pty_foreground_group,
    set_nonblocking, set_pty_size, shares_mounts, spawn_placed,
};
use witty_term::TermState;
use witty_term::ports::{
    AdoptSpec, EmulatorSettings, PtyError, SharedTerm, SpawnSpec, TerminalIo, TerminalSink,
    TerminalSpawner,
};

use crate::env::child_env;
use crate::feed::{End, Feeder, WriterMsg};
use crate::gate::Gate;

mod shell_name;
mod source;

use source::PtySource;

/// How long after SIGHUP a child may live before it is sent SIGKILL.
pub const KILL_GRACE: Duration = Duration::from_secs(2);

/// Spawns real PTY-backed terminals, and takes over those a crashed server left. A program starts in the control group
/// of this process; [`ScopedPtySpawner`] gives each its own.
#[derive(Clone, Copy, Debug, Default)]
pub struct PtySpawner;

impl TerminalSpawner for PtySpawner {
    fn spawn(
        &self,
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        Ok(Box::new(TerminalHandle::spawn(id, spec, sink)?))
    }

    fn adopt(
        &self,
        id: TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        Ok(Box::new(TerminalHandle::adopt(id, spec, sink)?))
    }
}

/// [`PtySpawner`], except that each program it starts is placed in a control group of its own before it runs
/// ([`spawn_placed`]). One that cannot be placed runs where [`PtySpawner`] would start it. A terminal taken over stays
/// in the group it is in.
pub struct ScopedPtySpawner {
    scopes: Arc<dyn ProcessScopes>,
}

impl ScopedPtySpawner {
    /// A spawner whose programs `scopes` places, each as its terminal's ([`ScopeLabel::Terminal`]).
    #[must_use]
    pub fn new(scopes: Arc<dyn ProcessScopes>) -> Self {
        Self { scopes }
    }
}

impl TerminalSpawner for ScopedPtySpawner {
    fn spawn(
        &self,
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        let handle = TerminalHandle::spawn_in(id, spec, sink, Some(&*self.scopes))?;
        Ok(Box::new(handle))
    }

    fn adopt(
        &self,
        id: TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        PtySpawner.adopt(id, spec, sink)
    }
}

/// How the reader learns the program's exit code once its output is drained: by
/// waiting for the child it spawned, or from the keeper for a terminal taken
/// over (`adopt`). Called once, on the reader thread.
pub(crate) type ExitCode = Box<dyn FnOnce() -> Option<i32> + Send>;

/// A program running on a PTY, however it started: what a terminal's threads
/// start from ([`TerminalHandle::start`]).
pub(crate) struct Started {
    /// The PTY master (the terminal's own copy).
    pub(crate) master: OwnedFd,
    /// A handle on the program, opened while it was unreaped.
    pub(crate) pidfd: ProcessHandle,
    /// The program's pid.
    pub(crate) pid: u32,
    /// The program started: a path or a name. `None` for a terminal taken over, which does not say.
    pub(crate) program: Option<String>,
    /// The emulator's size: the PTY's.
    pub(crate) cols: u16,
    pub(crate) rows: u16,
    /// The size of a cell in physical pixels, if the PTY has one from an earlier window.
    pub(crate) cell_pixels: Option<(u16, u16)>,
    pub(crate) emulator: EmulatorSettings,
    pub(crate) exit_code: ExitCode,
    /// The reader starts paused ([`TerminalIo::begin_pause`]).
    pub(crate) paused: bool,
    /// The screen the emulator starts with, as VT, and the time it is parsed at (the caller's reading of the clock,
    /// not read again here) ([`TermState::from_vt`]); `None` starts it blank.
    pub(crate) screen: Option<(Vec<u8>, Instant)>,
}

/// A running PTY terminal, spawned or taken over. Dropping it kills the child
/// (SIGHUP, then SIGKILL after 2 s); the reader thread sees the child exit
/// through its pidfd (or EOF/EIO on the PTY), drains what is readable, learns
/// its exit code (it waits for a child it spawned; the keeper reports one taken
/// over), reports `exited` and ends. The writer thread ends when the channel closes, or, if a
/// write is waiting on a program that does not read its input, when the drop
/// (or the reader, once it has reported `exited`) wakes it.
pub struct TerminalHandle {
    id: TerminalId,
    state: SharedTerm,
    writer_tx: Sender<WriterMsg>,
    master: OwnedFd,
    pidfd: Arc<ProcessHandle>,
    kill_started: AtomicBool,
    pending_reply: Arc<AtomicUsize>,
    /// The input the writer has not written yet.
    unwritten: Arc<Unwritten>,
    child_pid: u32,
    /// The process name of the program started; `None` when not known.
    started_as: Option<String>,
    /// Wakes the writer out of a write waiting on a full tty input queue.
    writer_waker: Arc<Waker>,
    /// The reader's pause gate, and the wake that brings an idle reader back to it.
    gate: Arc<Gate>,
    reader_waker: Arc<Waker>,
    writer_thread: Mutex<Option<thread::JoinHandle<()>>>,
}

/// The folder a shell starts in: `cwd` if it is a folder, else the home folder
/// if it is one (`None` if there is none or it is not a folder, and
/// the child uses its own home setting).
fn start_folder(id: TerminalId, cwd: Option<&str>) -> Result<Option<PathBuf>, PtyError> {
    match cwd {
        Some(dir) if Path::new(dir).is_dir() => Ok(Some(PathBuf::from(dir))),
        Some(dir) => Err(PtyError::NotAFolder {
            id,
            path: PathBuf::from(dir),
        }),
        None => Ok(witty_platform::home_dir().filter(|home| home.is_dir())),
    }
}

/// Starts `program` on `pair` in `cwd`, placed by `scopes` if given.
fn spawn_checked(
    id: TerminalId,
    spec: &SpawnSpec,
    pair: &portable_pty::PtyPair,
    cwd: Option<&Path>,
    program: &str,
    args: &[String],
    scopes: Option<&dyn ProcessScopes>,
) -> Result<ReapOnDrop, PtyError> {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args).env_clear();
    let env = child_env(std::env::vars_os(), &spec.env);
    if !env.iter().any(|(k, _)| k == "SHELL") {
        cmd.env("SHELL", witty_platform::pty_shell());
    }
    cmd.envs(env);
    // portable-pty's spawn_command repeats is_dir and silently falls back
    // to HOME. Have the child chdir exactly once, failing the spawn on error.
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    } else if let Some(home) = cmd
        .get_envs()
        .find_map(|(k, v)| (k == "HOME").then_some(v).flatten().map(PathBuf::from))
        .or_else(witty_platform::passwd_home)
    {
        cmd.current_dir(home);
    } else {
        cmd.current_dir("/");
    }
    let master = dup_master_fd(&*pair.master).map_err(|e| io_err(id, "dup master fd", e))?;
    witty_platform::attach_pty(&mut cmd, master.as_fd(), spec.cancelled.clone())
        .map_err(|e| io_err(id, "attach pty", e))?;
    let child = match scopes {
        Some(scopes) => {
            let label = ScopeLabel::Terminal(id);
            spawn_placed(&mut cmd, scopes, label, spec.cancelled.clone())
        }
        None => cmd.spawn(),
    }
    .map_err(|e| pty_err(id, "spawn command", &e))?;
    Ok(ReapOnDrop {
        id,
        child: Some(Box::new(child)),
    })
}

fn pty_err(id: TerminalId, op: &'static str, e: &impl std::fmt::Display) -> PtyError {
    PtyError::Pty {
        id,
        op,
        message: e.to_string(),
    }
}

pub(crate) fn io_err(id: TerminalId, op: &'static str, source: io::Error) -> PtyError {
    PtyError::Io { id, op, source }
}

/// The state a terminal starts with ([`Started`]): `screen`, or blank, at the PTY's size.
fn first_state(
    (cols, rows): (u16, u16),
    cell_pixels: Option<(u16, u16)>,
    emulator: EmulatorSettings,
    screen: Option<(Vec<u8>, Instant)>,
) -> TermState {
    let mut state = match screen {
        Some((vt, now)) => TermState::from_vt(cols, rows, emulator, &vt, now),
        None => TermState::with_settings(cols, rows, emulator),
    };
    if let Some((width, height)) = cell_pixels {
        state.set_cell_pixels(width, height);
    }
    state
}

impl TerminalHandle {
    /// Starts `spec.shell` on a new PTY with its reader and writer threads.
    ///
    /// # Errors
    /// The shell command is empty, `cwd` is not a folder, the PTY could not be opened, the program
    /// could not be started, or a thread could not be spawned.
    pub fn spawn(
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Self, PtyError> {
        Self::spawn_in(id, spec, sink, None)
    }

    /// [`Self::spawn`], with the program placed by `scopes` if given.
    #[allow(clippy::needless_pass_by_value)] // the spec is part of the by-value spawn contract
    fn spawn_in(
        id: TerminalId,
        spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
        scopes: Option<&dyn ProcessScopes>,
    ) -> Result<Self, PtyError> {
        let (program, args) = spec
            .shell
            .split_first()
            .ok_or(PtyError::EmptyShell { id })?;
        let cwd = start_folder(id, spec.cwd.as_deref())?;
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: spec.rows,
                cols: spec.cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| pty_err(id, "open pty", &e))?;
        let child = spawn_checked(id, &spec, &pair, cwd.as_deref(), program, args, scopes)?;
        // The child holds the slave; ours must close so EOF reaches the reader.
        drop(pair.slave);
        // The terminal keeps its own copy; portable-pty's closes here.
        let master = dup_master_fd(&*pair.master).map_err(|e| io_err(id, "dup master fd", e))?;
        let child_pid = child
            .pid()
            .ok_or_else(|| pty_err(id, "get child pid", &"no pid"))?;
        // Opened while the child is unreaped, so it cannot name a recycled pid.
        let pidfd = ProcessHandle::open(child_pid).map_err(|e| io_err(id, "open pidfd", e))?;
        let started = Started {
            master,
            pidfd,
            pid: child_pid,
            program: Some(program.clone()),
            cols: spec.cols,
            rows: spec.rows,
            cell_pixels: None,
            emulator: spec.emulator,
            // Until the reader calls this, the guard owns the child: if the
            // start fails, dropping it kills and reaps the child.
            exit_code: Box::new(move || wait_code(id, child.disarm())),
            paused: false,
            screen: None,
        };
        Self::start(id, started, sink)
    }

    /// Starts the writer and reader threads of terminal `id` on `started`'s
    /// PTY, with an emulator at its size holding `started.screen` (or blank),
    /// the reader paused if `started.paused`. The one start of every terminal,
    /// spawned or taken over.
    ///
    /// # Errors
    /// A copy of the master, a waker or a thread could not be had.
    pub(crate) fn start(
        id: TerminalId,
        started: Started,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Self, PtyError> {
        let Started {
            master,
            pidfd,
            pid,
            program,
            cols,
            rows,
            cell_pixels,
            emulator,
            exit_code,
            paused,
            screen,
        } = started;
        let read_fd = File::from(
            master
                .try_clone()
                .map_err(|e| io_err(id, "dup master fd", e))?,
        );
        let write_fd = File::from(
            master
                .try_clone()
                .map_err(|e| io_err(id, "dup master fd", e))?,
        );
        // Shared by the master and both duplicates (it belongs to the open file description):
        // the writer needs it to wait for "writable or woken" instead of blocking in a write.
        set_nonblocking(&write_fd).map_err(|e| io_err(id, "set the master non-blocking", e))?;
        let writer_waker =
            Arc::new(Waker::new().map_err(|e| io_err(id, "create the writer's waker", e))?);
        let reader_waker =
            Arc::new(Waker::new().map_err(|e| io_err(id, "create the reader's waker", e))?);
        let gate = Arc::new(Gate::new(paused));

        let state = SharedTerm::new(first_state((cols, rows), cell_pixels, emulator, screen));
        let (writer_tx, writer_rx) = unbounded::<WriterMsg>();
        let pending_reply = Arc::new(AtomicUsize::new(0));
        let unwritten = Arc::new(Unwritten::default());
        let pidfd = Arc::new(pidfd);

        let writer_thread = thread::Builder::new()
            .name(format!("witty-pty-write-{}", id.get()))
            .spawn({
                let pending = Arc::clone(&pending_reply);
                let unwritten = Arc::clone(&unwritten);
                let waker = Arc::clone(&writer_waker);
                move || write_loop(write_fd, &writer_rx, &pending, &unwritten, &waker)
            })
            .map_err(|e| io_err(id, "spawn writer thread", e))?;
        let reader = Reader {
            fd: read_fd,
            pid,
            pidfd: Arc::clone(&pidfd),
            gate: Arc::clone(&gate),
            waker: Arc::clone(&reader_waker),
            feeder: Feeder {
                id,
                state: state.clone(),
                sink,
                writer_tx: writer_tx.clone(),
                pending_reply: Arc::clone(&pending_reply),
            },
        };
        let wake_writer = Arc::clone(&writer_waker);
        thread::Builder::new()
            .name(format!("witty-pty-read-{}", id.get()))
            .spawn(move || {
                // A panic must not leave a stuck terminal: kill the child, then
                // report the exit as usual.
                let kill = || {
                    let _ = reader.pidfd.send_signal(Signal::Kill);
                };
                let ran = catch_unwind(AssertUnwindSafe(|| reader.run()));
                // Nothing reads the PTY any more: a pause need not wait for this reader.
                reader.gate.end();
                if let Ok(end) = ran {
                    end_child(id, &end, kill);
                } else {
                    tracing::error!(terminal = id.get(), "pty reader thread panicked");
                    kill();
                }
                let code = exit_code();
                reader.feeder.sink.exited(id, code);
                // The child is gone: input still waiting has no reader we owe it to.
                wake_writer.wake();
            })
            .map_err(|e| io_err(id, "spawn reader thread", e))?;

        Ok(Self {
            id,
            state,
            writer_tx,
            master,
            pidfd,
            kill_started: AtomicBool::new(false),
            pending_reply,
            unwritten,
            child_pid: pid,
            started_as: program.as_deref().and_then(shell_name::process_name_of),
            writer_waker,
            gate,
            reader_waker,
            writer_thread: Mutex::new(Some(writer_thread)),
        })
    }

    /// The PTY's foreground process group: the shell, or the job it runs.
    pub(crate) fn foreground_group(&self) -> io::Result<u32> {
        pty_foreground_group(self.master.as_fd())
    }
}

impl TerminalHandle {
    /// Bytes of terminal-generated replies queued for the PTY (test hook).
    #[doc(hidden)]
    pub fn pending_reply_bytes(&self) -> usize {
        self.pending_reply.load(Ordering::Relaxed)
    }

    /// The writer thread, so a test can see it end (test hook; `None` once taken).
    #[doc(hidden)]
    pub fn take_writer_thread(&self) -> Option<thread::JoinHandle<()>> {
        self.writer_thread.lock().take()
    }
}

impl TerminalIo for TerminalHandle {
    fn set_colors(&self, colors: witty_term::TerminalColors) {
        self.state.offer_colors(colors);
        self.reader_waker.wake();
    }

    fn shared(&self) -> &SharedTerm {
        &self.state
    }

    fn write(&self, bytes: Vec<u8>) {
        // Counted before it is queued, so it is never queued uncounted.
        let len = bytes.len();
        self.unwritten.input.fetch_add(len, Ordering::AcqRel);
        // Unbounded channel: never blocks. Fails only once the writer is gone.
        if self.writer_tx.send(WriterMsg::Input(bytes)).is_err() {
            self.unwritten.input.fetch_sub(len, Ordering::AcqRel);
        }
    }

    fn input_waiting(&self) -> bool {
        // A writer that ended writes nothing more: there is nothing to wait for (a reply the reader queued after its
        // last drain stays counted, see `abandon_queue`).
        !self.unwritten.ended.load(Ordering::Acquire)
            && (self.unwritten.input.load(Ordering::Acquire) > 0
                || self.pending_reply.load(Ordering::Acquire) > 0)
    }

    fn resize(&self, state: &mut TermState, cols: u16, rows: u16) -> Result<(), PtyError> {
        // The emulator is resized first, and the caller holds its lock until
        // the PTY is resized too: the program redraws on SIGWINCH, and the
        // reader cannot parse that redraw until the lock is released, by
        // which time the emulator already has the new size. (Resizing the
        // PTY first would let the redraw be parsed at the old size and
        // garble the screen.)
        state.resize(cols, rows);
        let resized = set_pty_size(self.master.as_fd(), cols, rows, state.text_pixels())
            .map_err(|e| io_err(self.id, "resize pty", e));
        // An idle reader sends the size report the program may be owed, once the caller lets go of the lock.
        self.reader_waker.wake();
        resized
    }

    fn foreground_is_shell(&self) -> bool {
        self.foreground_group().is_ok_and(|g| g == self.child_pid)
    }

    fn foreground_pid(&self) -> Option<u32> {
        // Once the child has exited the pty has no foreground group worth
        // naming (and its pid may name another process).
        if self.pidfd.has_exited() {
            return None;
        }
        self.foreground_group().ok().filter(|&p| p > 0)
    }

    fn shell_pid(&self) -> u32 {
        self.child_pid
    }

    fn shell_replaced(&self) -> bool {
        // Once the child has exited its pid may name another process.
        !self.pidfd.has_exited()
            && process_name(self.child_pid)
                .is_some_and(|name| !shell_name::is_shell(&name, self.started_as.as_deref()))
    }

    fn foreground_command(
        &self,
        pid: u32,
        wanted: &dyn Fn(&str) -> bool,
    ) -> Option<ForegroundCommand> {
        // Once the child has exited the pid may name another process.
        if self.pidfd.has_exited() {
            return None;
        }
        foreground_command(pid, wanted)
    }

    fn cwd(&self) -> Option<String> {
        // Once the child has exited its pid may name another process.
        if self.pidfd.has_exited() {
            return None;
        }
        proc_cwd(self.child_pid)
    }

    fn cwd_is_canonical(&self) -> bool {
        // The kernel writes the path with every symlink followed, as the child's mounts have it. Once the child has
        // exited its pid may name another process.
        !self.pidfd.has_exited() && shares_mounts(self.child_pid)
    }

    fn begin_pause(&self) {
        self.gate.begin_pause(|| self.reader_waker.wake());
    }

    fn await_pause(&self, deadline: Instant) -> Result<(), PtyError> {
        if self.gate.await_pause(deadline) {
            Ok(())
        } else {
            Err(io_err(
                self.id,
                "pause the reader",
                io::ErrorKind::TimedOut.into(),
            ))
        }
    }

    fn resume(&self) {
        self.gate.resume();
    }

    fn kill(&self) {
        // Errors mean the child is already gone, which is the goal.
        let _ = self.pidfd.send_signal(Signal::Hup);
        if self.pidfd.has_exited() || self.kill_started.swap(true, Ordering::AcqRel) {
            return;
        }
        // Escalate: a child that ignores SIGHUP gets SIGKILL after the grace
        // period. The pidfd makes this safe even if the child is reaped.
        let pidfd = Arc::clone(&self.pidfd);
        let spawned = thread::Builder::new()
            .name(format!("witty-pty-kill-{}", self.id.get()))
            .spawn(move || {
                if !matches!(pidfd.wait_exit(KILL_GRACE), Ok(true)) {
                    let _ = pidfd.send_signal(Signal::Kill);
                }
            });
        if spawned.is_err() {
            let _ = self.pidfd.send_signal(Signal::Kill);
        }
    }

    fn keeper_fds(&self) -> io::Result<(OwnedFd, OwnedFd)> {
        // `try_clone` duplicates close-on-exec.
        Ok((self.master.try_clone()?, self.pidfd.try_clone()?))
    }
}

impl Drop for TerminalHandle {
    fn drop(&mut self) {
        self.kill();
        // Nothing will send input any more; a write waiting on the program stops.
        self.writer_waker.wake();
        // A paused reader reads the killed program's last output and reports its exit, as any terminal's does.
        self.gate.resume();
    }
}

/// Owns a freshly spawned child until the reader thread, its output drained,
/// takes it to wait for its exit code. If spawning fails after the child
/// started, dropping the armed guard kills the child and
/// waits for it on a short-lived thread, so no zombie is left and the caller
/// (the router) never blocks on the child.
struct ReapOnDrop {
    id: TerminalId,
    child: Option<Box<dyn Child + Send + Sync>>,
}

impl ReapOnDrop {
    /// The child's pid, if it has one.
    fn pid(&self) -> Option<u32> {
        self.child.as_ref().and_then(|c| c.process_id())
    }

    /// Hands the child to its new owner; dropping the guard then does nothing.
    // Invariant: `child` is `Some` until this by-value call or `drop` takes it.
    #[allow(clippy::expect_used)]
    fn disarm(mut self) -> Box<dyn Child + Send + Sync> {
        self.child
            .take()
            .expect("a guard holds its child until disarmed")
    }
}

impl Drop for ReapOnDrop {
    fn drop(&mut self) {
        let Some(child) = self.child.take() else {
            return;
        };
        let id = self.id;
        // `kill` can poll for a quarter second, so it runs on the reap thread
        // with the wait. The child sits in a shared slot so that, if no thread
        // can be had, it is still here to be reaped inline: a zombie would
        // outlive this call for as long as the server runs.
        let slot = Arc::new(Mutex::new(Some(child)));
        let spawned = thread::Builder::new()
            .name(format!("witty-pty-reap-{}", id.get()))
            .spawn({
                let slot = Arc::clone(&slot);
                move || {
                    let taken = slot.lock().take();
                    if let Some(child) = taken {
                        kill_and_wait(id, child);
                    }
                }
            });
        if let Err(e) = spawned {
            tracing::warn!(terminal = id.get(), error = %e, "could not start reap thread; reaping inline");
            let taken = slot.lock().take();
            if let Some(child) = taken {
                kill_and_wait(id, child);
            }
        }
    }
}

fn kill_and_wait(id: TerminalId, mut child: Box<dyn Child + Send + Sync>) {
    if let Err(e) = child.kill() {
        tracing::debug!(terminal = id.get(), error = %e, "killing the child failed");
    }
    let _ = child.wait();
}

/// Maps the child's exit status to the code reported to the sink: the exit
/// code, or `None` if it was terminated by a signal or could not be waited on.
fn wait_code(id: TerminalId, mut child: Box<dyn Child + Send + Sync>) -> Option<i32> {
    match child.wait() {
        Ok(status) if status.signal().is_none() => i32::try_from(status.exit_code()).ok(),
        Ok(_) => None,
        Err(e) => {
            tracing::warn!(terminal = id.get(), error = %e, "waiting for child failed");
            None
        }
    }
}

/// What a terminal's writer has not written yet ([`TerminalIo::input_waiting`]): the replies are counted apart, in
/// the reader's cap (`pending_reply`).
#[derive(Debug, Default)]
struct Unwritten {
    /// Bytes of input queued, or in a write under way: added before it is queued, taken off once written or
    /// abandoned.
    input: AtomicUsize,
    /// The writer ended: nothing more is written.
    ended: AtomicBool,
}

/// Writes the channel's messages to the non-blocking `pty` in order, until the
/// channel closes, a write fails, or `waker` is woken while a write waits.
/// Every reply leaves `pending`, and every input `unwritten`, once written or
/// abandoned; `unwritten` is marked ended when it returns.
fn write_loop(
    mut pty: File,
    rx: &Receiver<WriterMsg>,
    pending: &AtomicUsize,
    unwritten: &Unwritten,
    waker: &Waker,
) {
    write_queue(&mut pty, rx, pending, unwritten, waker);
    unwritten.ended.store(true, Ordering::Release);
}

/// The body of [`write_loop`].
fn write_queue(
    pty: &mut File,
    rx: &Receiver<WriterMsg>,
    pending: &AtomicUsize,
    unwritten: &Unwritten,
    waker: &Waker,
) {
    for msg in rx {
        let (bytes, counted) = match msg {
            WriterMsg::Input(b) => (b, &unwritten.input),
            WriterMsg::Reply(b) => (b, pending),
        };
        let written = write_all_or_woken(pty, &bytes, waker);
        // Taken off only now: until the PTY took it, it was waiting.
        counted.fetch_sub(bytes.len(), Ordering::AcqRel);
        if !written {
            abandon_queue(rx, pending, unwritten);
            return;
        }
    }
}

/// Writes all of `bytes` to the non-blocking `pty`. When a write would block it
/// waits until the PTY is writable or `waker` is woken. `false` if it stopped
/// first: woken, or a write or the wait failed.
fn write_all_or_woken(pty: &mut File, mut bytes: &[u8], waker: &Waker) -> bool {
    while !bytes.is_empty() {
        match pty.write(bytes) {
            Ok(0) => return false,
            Ok(n) => bytes = &bytes[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                match poll_writable_or_woken(&*pty, waker, None) {
                    // Without a timeout the wait does not time out; either way, try again.
                    Ok(Writable::Ready | Writable::TimedOut) => {}
                    Ok(Writable::Woken) | Err(_) => return false,
                }
            }
            Err(_) => return false,
        }
    }
    true
}

/// Takes the replies still queued out of `pending`, and the input out of
/// `unwritten`, when the writer stops, so the counts stay what is queued for a
/// writer. A reply the reader queues after this drain is dropped with the
/// receiver and stays counted. That is harmless: the count only gates the
/// reader's later sends, which fail now that the receiver is gone (and uncount
/// themselves), and [`TerminalIo::input_waiting`] reads no count once the
/// writer ended. Input sent after it fails and uncounts itself.
fn abandon_queue(rx: &Receiver<WriterMsg>, pending: &AtomicUsize, unwritten: &Unwritten) {
    for msg in rx.try_iter() {
        match msg {
            WriterMsg::Reply(b) => pending.fetch_sub(b.len(), Ordering::AcqRel),
            WriterMsg::Input(b) => unwritten.input.fetch_sub(b.len(), Ordering::AcqRel),
        };
    }
}

struct Reader {
    pid: u32,
    fd: File,
    pidfd: Arc<ProcessHandle>,
    gate: Arc<Gate>,
    waker: Arc<Waker>,
    feeder: Feeder,
}

impl Reader {
    /// Reads until EOF, the child's exit or a failed wait (`Feeder::run`).
    fn run(&self) -> End {
        let mut src = PtySource {
            pty: &self.fd,
            pid: self.pid,
            child: &self.pidfd,
            waker: &self.waker,
        };
        self.feeder.run(&mut src, &self.gate)
    }
}

/// Ends the child after the reader stopped: only a failed wait leaves it
/// running, so only that kills it (with `kill`, which must tolerate a child
/// that already exited) and is logged above debug. Returns whether it killed.
fn end_child(id: TerminalId, end: &End, kill: impl FnOnce()) -> bool {
    let End::WaitFailed(e) = end else {
        return false;
    };
    tracing::warn!(terminal = id.get(), error = %e, "waiting on the terminal failed; killing the child");
    kill();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use portable_pty::{ChildKiller, ExitStatus};
    use std::sync::mpsc;

    #[test]
    fn disappearing_after_the_folder_check_never_runs_the_program_at_home() {
        let home = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let id = TerminalId::from(1);
        let cwd = start_folder(id, dir.path().to_str()).unwrap();
        dir.close().unwrap();
        let spec = SpawnSpec {
            env: vec![("HOME".into(), home.path().to_str().unwrap().into())],
            ..SpawnSpec::default()
        };
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        let cwd = cwd.as_deref();
        assert!(spawn_checked(id, &spec, &pair, cwd, "/bin/true", &[], None).is_err());
    }

    #[test]
    fn cancellation_after_the_folder_check_prevents_the_launch() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = Waker::new().unwrap();
        cancel.wake();
        let spec = SpawnSpec {
            cancelled: Some(Arc::new(cancel.as_fd().try_clone_to_owned().unwrap())),
            ..SpawnSpec::default()
        };
        let pair = native_pty_system().openpty(PtySize::default()).unwrap();
        assert!(
            spawn_checked(
                TerminalId::from(1),
                &spec,
                &pair,
                Some(dir.path()),
                "/bin/true",
                &[],
                None
            )
            .is_err()
        );
    }

    /// A child that records `kill` and `wait`; `wait` signals `reaped`.
    #[derive(Debug)]
    struct FakeChild {
        killed: Arc<AtomicBool>,
        waited: Arc<AtomicBool>,
        reaped: mpsc::SyncSender<()>,
        wait_error: Option<&'static str>,
    }

    impl ChildKiller for FakeChild {
        fn kill(&mut self) -> io::Result<()> {
            self.killed.store(true, Ordering::SeqCst);
            Ok(())
        }

        fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
            unreachable!("not used")
        }
    }

    impl Child for FakeChild {
        fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
            Ok(None)
        }

        fn wait(&mut self) -> io::Result<ExitStatus> {
            self.waited.store(true, Ordering::SeqCst);
            let _ = self.reaped.send(());
            if let Some(error) = self.wait_error {
                return Err(io::Error::other(error));
            }
            Ok(ExitStatus::with_exit_code(0))
        }

        fn process_id(&self) -> Option<u32> {
            None
        }
    }

    type Fake = (
        Box<FakeChild>,
        Arc<AtomicBool>,
        Arc<AtomicBool>,
        mpsc::Receiver<()>,
    );

    fn fake_child() -> Fake {
        let killed = Arc::new(AtomicBool::new(false));
        let waited = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::sync_channel(1);
        let child = FakeChild {
            killed: Arc::clone(&killed),
            waited: Arc::clone(&waited),
            reaped: tx,
            wait_error: None,
        };
        (Box::new(child), killed, waited, rx)
    }

    #[test]
    fn a_failed_child_wait_warns_and_reports_no_code() {
        let (mut child, _, _, _reaped) = fake_child();
        child.wait_error = Some("test wait failure");
        child.kill().unwrap();
        let log = tempfile::NamedTempFile::new().unwrap();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::WARN)
            .with_ansi(false)
            .with_writer(log.reopen().unwrap())
            .finish();
        let code = tracing::subscriber::with_default(subscriber, || {
            wait_code(TerminalId::from(71), child)
        });
        assert_eq!(code, None);
        let line = std::fs::read_to_string(log.path()).unwrap();
        assert!(
            line.contains("WARN")
                && line.contains("terminal=71")
                && line.contains("test wait failure"),
            "warning: {line:?}"
        );
    }

    #[test]
    fn armed_guard_kills_and_reaps_on_drop() {
        let (child, killed, waited, reaped) = fake_child();
        drop(ReapOnDrop {
            id: TerminalId::from(7),
            child: Some(child),
        });
        reaped.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(killed.load(Ordering::SeqCst) && waited.load(Ordering::SeqCst));
    }

    #[test]
    fn disarmed_guard_leaves_the_child_alone() {
        let (child, killed, waited, reaped) = fake_child();
        let guard = ReapOnDrop {
            id: TerminalId::from(7),
            child: Some(child),
        };
        let child = guard.disarm();
        assert!(reaped.recv_timeout(Duration::from_millis(100)).is_err());
        assert!(!killed.load(Ordering::SeqCst) && !waited.load(Ordering::SeqCst));
        drop(child);
    }

    #[test]
    fn only_a_failed_wait_kills_the_child() {
        let id = TerminalId::from(7);
        let ends = [
            (End::Eof, false),
            (End::ChildExited, false),
            (End::WaitFailed(io::Error::other("poll")), true),
        ];
        for (end, kills) in ends {
            let (mut child, killed, _waited, _reaped) = fake_child();
            let did = end_child(id, &end, || {
                let _ = child.kill();
            });
            assert_eq!(did, kills, "{end:?}");
            assert_eq!(killed.load(Ordering::SeqCst), kills, "{end:?}");
        }
    }

    /// A pipe standing in for the master: its write end non-blocking, as the master is.
    fn pipe_pty() -> (std::io::PipeReader, File) {
        let (r, w) = std::io::pipe().unwrap();
        let w = File::from(std::os::fd::OwnedFd::from(w));
        set_nonblocking(&w).unwrap();
        (r, w)
    }

    /// A writer running `write_loop` on its own thread over a pipe.
    struct Writer {
        tx: Sender<WriterMsg>,
        waker: Arc<Waker>,
        pending: Arc<AtomicUsize>,
        unwritten: Arc<Unwritten>,
        thread: thread::JoinHandle<()>,
    }

    impl Writer {
        /// Queues `bytes` as input, counted as `TerminalHandle::write` counts it.
        fn input(&self, bytes: &[u8]) {
            self.unwritten
                .input
                .fetch_add(bytes.len(), Ordering::AcqRel);
            self.tx.send(WriterMsg::Input(bytes.to_vec())).unwrap();
        }

        /// Bytes of input not written yet.
        fn input_left(&self) -> usize {
            self.unwritten.input.load(Ordering::Acquire)
        }
    }

    /// Runs `write_loop` on its own thread over `pty`.
    fn writer(pty: File) -> Writer {
        let (tx, rx) = unbounded();
        let waker = Arc::new(Waker::new().unwrap());
        let pending = Arc::new(AtomicUsize::new(0));
        let unwritten = Arc::new(Unwritten::default());
        let thread = thread::spawn({
            let (waker, pending, unwritten) = (
                Arc::clone(&waker),
                Arc::clone(&pending),
                Arc::clone(&unwritten),
            );
            move || write_loop(pty, &rx, &pending, &unwritten, &waker)
        });
        Writer {
            tx,
            waker,
            pending,
            unwritten,
            thread,
        }
    }

    fn reply(tx: &Sender<WriterMsg>, pending: &AtomicUsize, bytes: &[u8]) {
        pending.fetch_add(bytes.len(), Ordering::Relaxed);
        tx.send(WriterMsg::Reply(bytes.to_vec())).unwrap();
    }

    /// Waits up to 5 s for `thread` to end; the bound only catches a hang.
    fn ends(thread: &thread::JoinHandle<()>) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !thread.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        thread.is_finished()
    }

    #[test]
    fn messages_are_written_in_order_and_replies_uncounted() {
        let (mut r, w) = pipe_pty();
        let wr = writer(w);
        wr.input(b"ls");
        reply(&wr.tx, &wr.pending, b"\x1b[1;1R");
        wr.input(b"\r");
        drop(wr.tx);
        wr.thread.join().unwrap();
        let mut out = Vec::new();
        io::Read::read_to_end(&mut r, &mut out).unwrap();
        assert_eq!(out, b"ls\x1b[1;1R\r");
        assert_eq!(wr.pending.load(Ordering::Relaxed), 0);
        assert_eq!(wr.unwritten.input.load(Ordering::Acquire), 0);
        assert!(wr.unwritten.ended.load(Ordering::Acquire), "marked ended");
    }

    #[test]
    fn input_stays_counted_until_the_pty_took_all_of_it() {
        let (r, w) = pipe_pty();
        let wr = writer(w);
        // Far more than a pipe holds (64 KiB): nothing reads it yet, so the write waits.
        let big = vec![b'p'; 1024 * 1024];
        wr.input(&big);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(wr.input_left(), big.len(), "counted while the write waits");
        assert!(!wr.unwritten.ended.load(Ordering::Acquire));
        let reading = thread::spawn(move || {
            let mut out = Vec::new();
            io::Read::read_to_end(&mut &r, &mut out).unwrap();
            out.len()
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        while wr.input_left() > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(wr.input_left(), 0, "taken off once written");
        drop(wr.tx);
        wr.thread.join().unwrap();
        assert_eq!(reading.join().unwrap(), big.len());
    }

    #[test]
    fn a_write_larger_than_the_pipe_waits_and_completes() {
        let (r, w) = pipe_pty();
        let wr = writer(w);
        // Far more than a pipe holds (64 KiB): the writer waits for room several times.
        let big: Vec<u8> = (0..1024 * 1024).map(|i: u32| (i % 251) as u8).collect();
        wr.input(&big);
        drop(wr.tx);
        let reading = thread::spawn(move || {
            let mut out = Vec::new();
            io::Read::read_to_end(&mut &r, &mut out).unwrap();
            out
        });
        wr.thread.join().unwrap();
        assert!(reading.join().unwrap() == big, "every byte, in order");
    }

    #[test]
    fn a_blocked_write_ends_when_woken_and_uncounts_every_reply() {
        let (_r, w) = pipe_pty();
        let wr = writer(w);
        // Nothing reads the pipe: this reply blocks the writer, the rest stays queued.
        reply(&wr.tx, &wr.pending, &vec![b'r'; 1024 * 1024]);
        wr.input(b"queued input");
        reply(&wr.tx, &wr.pending, b"queued reply");
        // The channel stays open (`tx` lives): only the wake can end the loop.
        wr.waker.wake();
        assert!(ends(&wr.thread), "the woken writer ended");
        assert_eq!(wr.pending.load(Ordering::Relaxed), 0);
        assert_eq!(wr.input_left(), 0, "the input left is uncounted");
        assert!(wr.unwritten.ended.load(Ordering::Acquire), "marked ended");
    }

    #[test]
    fn a_failed_wait_calls_kill_once() {
        // Once, even if the child already exited: the kill is a pidfd signal, and ESRCH on an
        // exited child is ignored.
        let end = End::WaitFailed(io::Error::other("poll"));
        let mut attempts = 0;
        assert!(end_child(TerminalId::from(7), &end, || attempts += 1));
        assert_eq!(attempts, 1);
    }
}
