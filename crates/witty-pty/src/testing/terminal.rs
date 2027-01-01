//! A scripted terminal: its script ([`TerminalScript`]) and its
//! [`TerminalIo`] ([`ScriptedTerminal`]).

use std::io;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, unbounded};
use parking_lot::Mutex;
use witty_core::{ForegroundCommand, TerminalId};
use witty_term::ports::{AdoptSpec, PtyError, SharedTerm, SpawnSpec, TerminalIo, TerminalSink};
use witty_term::{EventBatch, TermState};

use crate::feed::{BATCH, Elsewhere, Feeder, Front, Source, Wait, WriterMsg};

/// The first scripted shell pid. Above Linux's largest pid (2^22), so no
/// `/proc` entry names it.
pub(super) const PID_BASE: u32 = 1 << 30;
/// How often the exit watch of a terminal taken over checks whether it has ended.
const EXIT_POLL: Duration = Duration::from_millis(50);
/// How many looks at [`TerminalIo::input_waiting`] a program that [reads only while
/// unpaused](TerminalScript::read_input_only_while_unpaused) takes to read what waits, once it can.
const CATCH_UP_POLLS: usize = 3;

/// Drives one scripted terminal. Clones drive the same terminal; all methods
/// may be called from any thread.
#[derive(Clone)]
pub struct TerminalScript(Arc<Inner>);

struct Inner {
    feeder: Feeder,
    /// The writer's queue: input and replies, as a PTY terminal's writer gets them.
    queue: Receiver<WriterMsg>,
    /// What [`TerminalScript::take_written`] and [`TerminalScript::take_replies`] have not taken.
    taken: Mutex<Taken>,
    /// Held while output feeds the sink and while the terminal ends (see the module docs).
    life: Mutex<Life>,
    /// Set once, under `life`; read without it by the calls that only ask.
    ended: AtomicBool,
    /// The program does not read its input: what the server writes waits ([`TerminalScript::stall_input`]).
    input_stalled: AtomicBool,
    /// The program reads its input only while the terminal is not paused
    /// ([`TerminalScript::read_input_only_while_unpaused`]).
    reads_while_unpaused: AtomicBool,
    /// Looks at [`TerminalIo::input_waiting`] left before such a program has read what waits.
    catch_up: AtomicUsize,
    kills: AtomicUsize,
    shell_pid: u32,
    cwd: Mutex<Option<String>>,
    /// What [`TerminalIo::cwd_is_canonical`] says until the end ([`TerminalScript::set_cwd_canonical`]).
    cwd_canonical: AtomicBool,
    /// How many times [`TerminalIo::cwd`] was called.
    cwd_reads: AtomicUsize,
    foreground: Mutex<Option<u32>>,
    /// What [`TerminalIo::shell_replaced`] says until the end ([`TerminalScript::set_replaced`]).
    replaced: AtomicBool,
    /// How many times [`TerminalIo::foreground_pid`] was called.
    foreground_reads: AtomicUsize,
    /// How many times [`TerminalIo::shell_replaced`] was called.
    replaced_reads: AtomicUsize,
    /// What [`TerminalIo::foreground_command`] says until the end ([`TerminalScript::set_foreground_command`]).
    command: Mutex<Option<ForegroundCommand>>,
    /// How many times [`TerminalIo::foreground_command`] was called.
    name_reads: AtomicUsize,
    /// How many of those calls wanted the name.
    argument_reads: AtomicUsize,
    /// The pause's calls, in order, each with the name of the thread it ran on ([`TerminalScript::pause_calls`]).
    pause_calls: Mutex<Vec<(&'static str, Option<String>)>>,
}

#[derive(Clone, Copy)]
enum Job {
    Shell,
    Remote,
}

struct Life {
    /// A kill only counts (the program ignores the hangup).
    held: bool,
    events: EventBatch,
    elsewhere: Elsewhere,
    job: Job,
    /// Paused ([`TerminalIo::begin_pause`]): output waits in `waiting`, and an exit in `exit_waiting`, as a PTY's wait
    /// in the kernel's buffer while its reader is parked, until [`TerminalIo::resume`].
    paused: bool,
    waiting: Vec<u8>,
    exit_waiting: Option<WaitingExit>,
    /// From now on a pause fails, as a reader that does not park in time makes it.
    refuse_pause: bool,
    /// The program ends as the terminal is next paused ([`TerminalScript::exit_at_the_pause`]).
    exit_at_pause: Option<WaitingExit>,
}

/// An exit that came while paused, with its code (`None`: a signal).
struct WaitingExit(Option<i32>);

#[derive(Default)]
struct Taken {
    written: Vec<u8>,
    replies: Vec<u8>,
}

impl TerminalScript {
    /// A terminal spawned from `spec`, reporting to `sink`.
    pub(super) fn start(id: TerminalId, spec: &SpawnSpec, sink: Arc<dyn TerminalSink>) -> Self {
        let state = SharedTerm::new(TermState::with_settings(
            spec.cols,
            spec.rows,
            spec.emulator,
        ));
        let (writer_tx, queue) = unbounded();
        let shell_pid = PID_BASE + u32::try_from(id.get() % u64::from(PID_BASE)).unwrap_or(0);
        Self(Arc::new(Inner {
            feeder: Feeder {
                id,
                state,
                sink,
                writer_tx,
                pending_reply: Arc::new(AtomicUsize::new(0)),
            },
            queue,
            taken: Mutex::new(Taken::default()),
            life: Mutex::new(Life {
                held: false,
                events: EventBatch::new(),
                elsewhere: Elsewhere::default(),
                job: Job::Shell,
                paused: false,
                waiting: Vec::new(),
                exit_waiting: None,
                refuse_pause: false,
                exit_at_pause: None,
            }),
            ended: AtomicBool::new(false),
            input_stalled: AtomicBool::new(false),
            reads_while_unpaused: AtomicBool::new(false),
            catch_up: AtomicUsize::new(0),
            kills: AtomicUsize::new(0),
            shell_pid,
            cwd: Mutex::new(spec.cwd.clone()),
            cwd_canonical: AtomicBool::new(true),
            cwd_reads: AtomicUsize::new(0),
            foreground: Mutex::new(Some(shell_pid)),
            replaced: AtomicBool::new(false),
            foreground_reads: AtomicUsize::new(0),
            replaced_reads: AtomicUsize::new(0),
            command: Mutex::new(None),
            name_reads: AtomicUsize::new(0),
            argument_reads: AtomicUsize::new(0),
            pause_calls: Mutex::new(Vec::new()),
        }))
    }

    /// A terminal taken over from `spec` (its descriptors are dropped: a scripted terminal has no PTY), at
    /// 80 x 24, with `spec.screen` or blank, paused when `spec.paused` says so. The exit code the keeper sends on `spec.exit` ends it, as [`exit`](Self::exit) does; a thread
    /// waits for it until the terminal has ended or the keeper is gone.
    pub(super) fn adopt(
        id: TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> io::Result<Self> {
        let started = SpawnSpec {
            cols: 80,
            rows: 24,
            emulator: spec.emulator,
            ..SpawnSpec::default()
        };
        let script = Self::start(id, &started, sink);
        if let Some(vt) = spec.screen {
            let screen =
                TermState::from_vt(started.cols, started.rows, spec.emulator, &vt, spec.now);
            script.0.feeder.state.with(|s| *s = screen);
        }
        script.0.life.lock().paused = spec.paused;
        let watched = script.clone();
        let exit = spec.exit;
        std::thread::Builder::new()
            .name(format!("witty-scripted-exit-{}", id.get()))
            .spawn(move || {
                loop {
                    match exit.recv_timeout(EXIT_POLL) {
                        Ok(code) => return watched.exit(code),
                        Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => {
                            if watched.0.ended.load(Ordering::Acquire) {
                                return;
                            }
                        }
                    }
                }
            })?;
        Ok(script)
    }

    /// The program writes `bytes`: they are parsed in batches of up to 1 MiB,
    /// each routed and signalled as a PTY terminal's reader does, before this
    /// returns. While the terminal is paused they wait, unparsed, until it
    /// resumes. Dropped, with no sink call, once the terminal has ended.
    pub fn output(&self, bytes: &[u8]) {
        let mut life = self.0.life.lock();
        if self.0.ended.load(Ordering::Acquire) {
            return;
        }
        if life.paused {
            life.waiting.extend_from_slice(bytes);
            return;
        }
        self.feed(&mut life, bytes);
    }

    /// Parses `bytes` as [`output`](Self::output) does, under the held script lock `life`.
    fn feed(&self, life: &mut Life, bytes: &[u8]) {
        self.0.feeder.report_size();
        let mut src = Bytes(bytes, life.job);
        let mut buf = vec![0; bytes.len().min(BATCH)];
        while !src.0.is_empty() {
            self.0
                .feeder
                .batch(&mut src, &mut life.elsewhere, &mut buf, &mut life.events);
        }
    }

    /// The input the server wrote since the last take ([`TerminalIo::write`]),
    /// without the emulator's query replies.
    pub fn take_written(&self) -> Vec<u8> {
        std::mem::take(&mut self.drain().written)
    }

    /// The emulator's replies to queries in the output since the last take, and the size report a resize owes unless
    /// the terminal is paused. A PTY terminal's reader sends that report on its own thread; there is none here, and
    /// neither a resize nor [`TerminalIo::resume`] may wait for the terminal's lock.
    /// Taking them drains them, as a PTY terminal's writer does; until then
    /// they count against the pending replies' cap (64 KiB).
    pub fn take_replies(&self) -> Vec<u8> {
        if !self.is_paused() {
            self.0.feeder.report_size();
        }
        std::mem::take(&mut self.drain().replies)
    }

    /// The program exits with `code` (`None`: killed by a signal): the sink's
    /// `exited` is called now, unless the terminal has already ended, or once
    /// it resumes while it is paused.
    pub fn exit(&self, code: Option<i32>) {
        let mut life = self.0.life.lock();
        if life.paused {
            life.exit_waiting.get_or_insert(WaitingExit(code));
            return;
        }
        self.end(&life, code);
    }

    /// Whether the terminal is paused ([`TerminalIo::begin_pause`]).
    pub fn is_paused(&self) -> bool {
        self.0.life.lock().paused
    }

    /// Every call of [`TerminalIo::begin_pause`] and [`TerminalIo::await_pause`] so far, in order: the method's name
    /// and the name of the thread it ran on.
    pub fn pause_calls(&self) -> Vec<(&'static str, Option<String>)> {
        self.0.pause_calls.lock().clone()
    }

    /// Records a call of the pause ([`pause_calls`](Self::pause_calls)).
    fn record_pause_call(&self, method: &'static str) {
        let thread = std::thread::current().name().map(str::to_owned);
        self.0.pause_calls.lock().push((method, thread));
    }

    /// The program exits with `code` as the terminal is next paused: its exit is reported then, instead of the pause,
    /// as a PTY terminal's reader reports an exit it saw just before the pause instead of parking (a pause of an
    /// ended reader returns at once). Until then the terminal runs on.
    pub fn exit_at_the_pause(&self, code: Option<i32>) {
        self.0.life.lock().exit_at_pause = Some(WaitingExit(code));
    }

    /// From now on a pause fails ([`TerminalIo::await_pause`] returns an error, and the terminal runs on), as when
    /// a PTY terminal's reader does not park in time.
    pub fn refuse_pause(&self) {
        self.0.life.lock().refuse_pause = true;
    }

    /// From now on the program does not read its input, as one busy with other work: what the server writes waits
    /// in the writer's queue, and [`TerminalIo::input_waiting`] says so, until a take ([`take_written`]) reads it.
    ///
    /// [`take_written`]: Self::take_written
    pub fn stall_input(&self) {
        self.0.input_stalled.store(true, Ordering::Release);
    }

    /// From now on the program reads its input only while the terminal is not paused, as a line editor blocked on
    /// writing its echo to a reader that is parked: while paused, what the server writes waits in the writer's queue
    /// and [`TerminalIo::input_waiting`] says so; a few looks after this call or a resume, the program reads what
    /// waits (into what [`take_written`] returns), and from then on reads at once until the next pause.
    ///
    /// [`take_written`]: Self::take_written
    pub fn read_input_only_while_unpaused(&self) {
        self.0.catch_up.store(CATCH_UP_POLLS, Ordering::Release);
        self.0.reads_while_unpaused.store(true, Ordering::Release);
    }

    /// From now on a kill (or dropping the terminal) only counts: the
    /// terminal runs until [`exit`](Self::exit).
    pub fn hold_kill(&self) {
        self.0.life.lock().held = true;
    }

    /// How many times [`TerminalIo::kill`] was called.
    pub fn kills(&self) -> usize {
        self.0.kills.load(Ordering::SeqCst)
    }

    /// The working folder [`TerminalIo::cwd`] reports from now on (at first,
    /// the spec's `cwd`).
    pub fn set_cwd(&self, cwd: Option<String>) {
        *self.0.cwd.lock() = cwd;
    }

    /// Whether [`TerminalIo::cwd_is_canonical`] says so from now on (at first, it does), until the terminal ends.
    pub fn set_cwd_canonical(&self, canonical: bool) {
        self.0.cwd_canonical.store(canonical, Ordering::Release);
    }

    /// How many times [`TerminalIo::cwd`] was called (a PTY terminal's call reads `/proc`).
    pub fn cwd_reads(&self) -> usize {
        self.0.cwd_reads.load(Ordering::SeqCst)
    }

    /// Whether the reader sees a program that reaches elsewhere. A change
    /// represents a new job, independent of the pid reported to the router.
    pub fn set_elsewhere(&self, on: bool) {
        self.0.life.lock().job = if on { Job::Remote } else { Job::Shell };
    }

    /// The shell's pid, as [`TerminalIo::shell_pid`] reports it: set it in front to put the shell back there.
    pub fn shell_pid(&self) -> u32 {
        self.0.shell_pid
    }

    /// The foreground process [`TerminalIo::foreground_pid`] reports from now
    /// on (at first, the shell's pid; [`TerminalIo::foreground_is_shell`]
    /// compares it with that).
    pub fn set_foreground(&self, pid: Option<u32>) {
        *self.0.foreground.lock() = pid;
    }

    /// Whether a program replaced the shell (`exec`), as [`TerminalIo::shell_replaced`] says from now on (at first,
    /// none did), until the terminal ends. The foreground process stays the one the script set.
    pub fn set_replaced(&self, replaced: bool) {
        self.0.replaced.store(replaced, Ordering::Release);
    }

    /// How many times [`TerminalIo::shell_replaced`] was called (a PTY terminal's call reads `/proc`).
    pub fn replaced_reads(&self) -> usize {
        self.0.replaced_reads.load(Ordering::SeqCst)
    }

    /// How many times [`TerminalIo::foreground_pid`] was called (a PTY terminal's call is an ioctl).
    pub fn foreground_reads(&self) -> usize {
        self.0.foreground_reads.load(Ordering::SeqCst)
    }

    /// The front program [`TerminalIo::foreground_command`] reports from now on (at first, none), until the terminal
    /// ends. The foreground process stays the one the script set; of any other process nothing is known.
    pub fn set_foreground_command(&self, command: Option<ForegroundCommand>) {
        *self.0.command.lock() = command;
    }

    /// How many times [`TerminalIo::foreground_command`] was called (a PTY terminal's call reads the name from
    /// `/proc`).
    pub fn name_reads(&self) -> usize {
        self.0.name_reads.load(Ordering::SeqCst)
    }

    /// How many of the [`name_reads`](Self::name_reads) found a wanted name (a PTY terminal then reads the arguments
    /// too, which can wait for the program).
    pub fn argument_reads(&self) -> usize {
        self.0.argument_reads.load(Ordering::SeqCst)
    }

    /// The terminal's emulator state.
    pub fn shared(&self) -> SharedTerm {
        self.0.feeder.state.clone()
    }

    /// Moves the writer's queue into what the takes return.
    fn drain(&self) -> parking_lot::MutexGuard<'_, Taken> {
        let mut taken = self.0.taken.lock();
        for msg in self.0.queue.try_iter() {
            match msg {
                WriterMsg::Input(b) => taken.written.extend(b),
                WriterMsg::Reply(b) => {
                    self.0
                        .feeder
                        .pending_reply
                        .fetch_sub(b.len(), Ordering::Relaxed);
                    taken.replies.extend(b);
                }
            }
        }
        taken
    }

    /// Ends the terminal with `code` unless it has ended. `_life` is the held
    /// script lock, so no output's sink calls can follow.
    fn end(&self, _life: &Life, code: Option<i32>) {
        if !self.0.ended.swap(true, Ordering::AcqRel) {
            self.0.feeder.sink.exited(self.0.feeder.id, code);
        }
    }

    /// A hangup: ends the terminal as killed, unless the script holds it; while it is paused, once it resumes.
    fn hang_up(&self) {
        let mut life = self.0.life.lock();
        if life.held {
            return;
        }
        if life.paused {
            life.exit_waiting.get_or_insert(WaitingExit(None));
            return;
        }
        self.end(&life, None);
    }

    /// Lets a paused terminal go on: what waited is parsed, then a waiting exit ends it.
    fn resume(&self) {
        let mut life = self.0.life.lock();
        if !std::mem::replace(&mut life.paused, false) {
            return;
        }
        self.0.catch_up.store(CATCH_UP_POLLS, Ordering::Release);
        let waiting = std::mem::take(&mut life.waiting);
        if !waiting.is_empty() && !self.0.ended.load(Ordering::Acquire) {
            self.feed(&mut life, &waiting);
        }
        if let Some(WaitingExit(code)) = life.exit_waiting.take() {
            self.end(&life, code);
        }
    }
}

/// A scripted terminal's [`TerminalIo`]. Dropping it hangs up, as dropping a
/// PTY terminal kills its child; that is not counted in
/// [`TerminalScript::kills`].
pub struct ScriptedTerminal(pub(super) TerminalScript);

impl TerminalIo for ScriptedTerminal {
    fn set_colors(&self, colors: witty_term::TerminalColors) {
        self.shared().offer_colors(colors);
        self.0.0.feeder.apply_colors();
    }

    fn shared(&self) -> &SharedTerm {
        &self.0.0.feeder.state
    }

    fn write(&self, bytes: Vec<u8>) {
        if !self.0.0.ended.load(Ordering::Acquire) {
            let _ = self.0.0.feeder.writer_tx.send(WriterMsg::Input(bytes));
        }
    }

    fn resize(&self, state: &mut TermState, cols: u16, rows: u16) -> Result<(), PtyError> {
        state.resize(cols, rows);
        Ok(())
    }

    fn foreground_is_shell(&self) -> bool {
        self.foreground_pid() == Some(self.0.0.shell_pid)
    }

    fn foreground_pid(&self) -> Option<u32> {
        self.0.0.foreground_reads.fetch_add(1, Ordering::SeqCst);
        if self.0.0.ended.load(Ordering::Acquire) {
            return None;
        }
        *self.0.0.foreground.lock()
    }

    fn shell_pid(&self) -> u32 {
        self.0.0.shell_pid
    }

    fn shell_replaced(&self) -> bool {
        self.0.0.replaced_reads.fetch_add(1, Ordering::SeqCst);
        !self.0.0.ended.load(Ordering::Acquire) && self.0.0.replaced.load(Ordering::Acquire)
    }

    fn foreground_command(
        &self,
        pid: u32,
        wanted: &dyn Fn(&str) -> bool,
    ) -> Option<ForegroundCommand> {
        self.0.0.name_reads.fetch_add(1, Ordering::SeqCst);
        if self.0.0.ended.load(Ordering::Acquire) || *self.0.0.foreground.lock() != Some(pid) {
            return None;
        }
        let command = self.0.0.command.lock().clone();
        let command = command.filter(|command| wanted(&command.name))?;
        self.0.0.argument_reads.fetch_add(1, Ordering::SeqCst);
        Some(command)
    }

    fn cwd(&self) -> Option<String> {
        self.0.0.cwd_reads.fetch_add(1, Ordering::SeqCst);
        if self.0.0.ended.load(Ordering::Acquire) {
            return None;
        }
        self.0.0.cwd.lock().clone()
    }

    fn cwd_is_canonical(&self) -> bool {
        !self.0.0.ended.load(Ordering::Acquire) && self.0.0.cwd_canonical.load(Ordering::Acquire)
    }

    /// While the script [stalls](TerminalScript::stall_input) the input, whether anything waits in the writer's
    /// queue. For a program that [reads only while unpaused](TerminalScript::read_input_only_while_unpaused), the
    /// same while paused; once not, `true` for a few looks, then the program reads what waits. Otherwise the program
    /// reads at once, and nothing waits.
    fn input_waiting(&self) -> bool {
        let inner = &self.0.0;
        if inner.queue.is_empty() {
            return false;
        }
        if inner.input_stalled.load(Ordering::Acquire) {
            return true;
        }
        if !inner.reads_while_unpaused.load(Ordering::Acquire) {
            return false;
        }
        if self.0.is_paused() {
            return true;
        }
        let catching_up = inner
            .catch_up
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            .is_ok();
        if !catching_up {
            drop(self.0.drain());
        }
        catching_up
    }

    /// Pauses the terminal once output running on another thread is parsed: from now on output and an exit wait
    /// until [`resume`](TerminalIo::resume). Does nothing once the script [refuses](TerminalScript::refuse_pause) a
    /// pause, leaving the terminal running. Nothing after the end; a program that
    /// [exits at the pause](TerminalScript::exit_at_the_pause) ends it.
    fn begin_pause(&self) {
        self.0.record_pause_call("begin_pause");
        let mut life = self.0.0.life.lock();
        if life.refuse_pause {
            return;
        }
        if let Some(WaitingExit(code)) = life.exit_at_pause.take() {
            self.0.end(&life, code);
        }
        if !self.0.0.ended.load(Ordering::Acquire) {
            life.paused = true;
        }
    }

    /// At once: the pause [`begin_pause`](TerminalIo::begin_pause) asked took effect then. Fails once the script
    /// [refuses](TerminalScript::refuse_pause) a pause, as a PTY terminal's reader that does not park by the deadline
    /// makes it.
    fn await_pause(&self, _deadline: Instant) -> Result<(), PtyError> {
        self.0.record_pause_call("await_pause");
        if self.0.0.life.lock().refuse_pause {
            return Err(PtyError::Io {
                id: self.0.0.feeder.id,
                op: "pause the reader",
                source: io::ErrorKind::TimedOut.into(),
            });
        }
        Ok(())
    }

    /// Parses what waited while paused, then reports a waiting exit. Does nothing when not paused.
    fn resume(&self) {
        self.0.resume();
    }

    /// Counts the kill, then ends the terminal (`exited(None)`, on this
    /// thread, after any output running on another) unless the script holds
    /// it; while paused, once it resumes. Harmless after the end.
    fn kill(&self) {
        self.0.0.kills.fetch_add(1, Ordering::SeqCst);
        self.0.hang_up();
    }

    fn keeper_fds(&self) -> io::Result<(OwnedFd, OwnedFd)> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

impl Drop for ScriptedTerminal {
    /// Resumes a paused terminal, as dropping a PTY terminal does, then hangs up.
    fn drop(&mut self) {
        self.0.resume();
        self.0.hang_up();
    }
}

/// Scripted output and the job in front for [`Feeder::batch`]. The caller never waits.
struct Bytes<'a>(&'a [u8], Job);

impl Source for Bytes<'_> {
    fn front(&mut self) -> Option<Front> {
        Some(match self.1 {
            Job::Shell => Front {
                pid: 1,
                shell: true,
            },
            Job::Remote => Front {
                pid: 2,
                shell: false,
            },
        })
    }
    fn is_elsewhere(&mut self, _: u32) -> bool {
        matches!(self.1, Job::Remote)
    }

    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min(self.0.len());
        let (now, rest) = self.0.split_at(n);
        buf[..n].copy_from_slice(now);
        self.0 = rest;
        Ok(n)
    }

    fn ready(&mut self) -> bool {
        !self.0.is_empty()
    }

    fn wait(&mut self, _timeout: Option<Duration>) -> Wait {
        if self.0.is_empty() {
            Wait::TimedOut
        } else {
            Wait::Ready {
                pty: true,
                child: false,
            }
        }
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn recheck(&mut self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use witty_term::TermEvent;

    use super::*;

    #[derive(Default)]
    struct Counting(AtomicUsize);

    impl TerminalSink for Counting {
        fn damaged(&self, _t: TerminalId) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
        fn events(&self, _t: TerminalId, _ev: Vec<TermEvent>) {}
        fn exited(&self, _t: TerminalId, _code: Option<i32>) {}
    }

    #[test]
    fn output_longer_than_a_batch_is_signalled_once_per_batch() {
        let sink = Arc::new(Counting::default());
        let spec = SpawnSpec {
            shell: vec!["sh".into()],
            cols: 80,
            rows: 24,
            ..SpawnSpec::default()
        };
        let script = TerminalScript::start(TerminalId::from(1), &spec, sink.clone());
        script.output(&vec![b'x'; BATCH + 1]);
        assert_eq!(sink.0.load(Ordering::SeqCst), 2);
    }
}
