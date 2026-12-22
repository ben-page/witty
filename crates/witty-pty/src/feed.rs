//! The reader's loop: wait for output, the child's exit or the pending
//! synchronized-update or foreground check deadline; read, parse, route events, signal damage.
//!
//! It runs against a [`Source`], so the loop and the batch contract are
//! tested with a scripted source and a time the test controls instead of a
//! real PTY and clock. `io` owns the descriptors, the threads and the child.
//! The scripted terminals of `testing` feed their output through the same
//! [`Feeder::batch`] on the caller's thread.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use witty_core::TerminalId;
use witty_term::ports::{SharedTerm, TerminalSink};
use witty_term::{EventBatch, TermEvent, TermState};

use crate::gate::Gate;

mod elsewhere;
pub(crate) use elsewhere::Elsewhere;

/// Most bytes read (and parsed) per batch, that is per damage signal.
pub(crate) const BATCH: usize = 1024 * 1024;
/// Most output drained after the child has exited (a background job may keep
/// the PTY open and flooding).
pub(crate) const EXIT_DRAIN_LIMIT: usize = 4 * BATCH;
/// Most terminal-generated reply bytes (DA/DSR answers) queued for the PTY.
/// A batch's replies are queued whole as one message or dropped whole; user
/// input is never dropped.
pub(crate) const MAX_PENDING_REPLY_BYTES: usize = 64 * 1024;

/// What the writer thread sends to the PTY.
pub(crate) enum WriterMsg {
    /// User input; never dropped.
    Input(Vec<u8>),
    /// The replies of one batch to terminal queries; counted in `pending_reply`.
    Reply(Vec<u8>),
}

/// What a [`Source::wait`] saw.
#[derive(Debug)]
pub(crate) enum Wait {
    /// Output is readable (or the PTY hung up: a read reports it), the child
    /// has exited, or both. At least one is true.
    Ready { pty: bool, child: bool },
    /// The timeout passed with neither.
    TimedOut,
    /// The reader's waker was woken (a pause asks the reader back to its gate); the wake is taken back.
    Woken,
    /// The wait itself failed (an interrupted wait is retried, not this).
    Failed(io::Error),
}

/// Why [`Feeder::run`] returned.
#[derive(Debug)]
pub(crate) enum End {
    /// The stream ended (EOF, or EIO once the slave closed).
    Eof,
    /// The child exited and its remaining output was drained, up to
    /// [`EXIT_DRAIN_LIMIT`].
    ChildExited,
    /// The wait failed; the child may still be running.
    WaitFailed(io::Error),
}

/// The foreground process group and whether it is the terminal’s own job.
#[derive(Clone, Copy)]
pub(crate) struct Front {
    pub(crate) pid: u32,
    pub(crate) shell: bool,
}

/// Where the reader gets PTY output, the child's exit and the time.
pub(crate) trait Source {
    /// The foreground group if known. Asked on the reader thread without the state lock.
    fn front(&mut self) -> Option<Front>;
    /// Whether the group leader reaches another machine or container. False if unknown.
    fn is_elsewhere(&mut self, pid: u32) -> bool;
    /// One read. Called only when output is readable: the first read of a
    /// batch follows a [`wait`](Self::wait) that saw output, later ones a
    /// [`ready`](Self::ready) that returned true. It never blocks: the PTY is
    /// non-blocking, so a read after a raced readiness reports `WouldBlock`,
    /// which ends the batch (not the stream).
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    /// More output can be read now without blocking.
    fn ready(&mut self) -> bool;
    /// Waits until output is readable or the child has exited, or `timeout`
    /// passes (`None` waits without a timeout), or the reader is woken. An
    /// interrupted wait is retried with the time that remains.
    fn wait(&mut self, timeout: Option<Duration>) -> Wait;
    /// The time now, given to the terminal with every parse and used for the
    /// wait's timeout.
    fn now(&self) -> Instant;
    /// Once the child has exited and the PTY reads empty: waits briefly for
    /// late output (the kernel moves PTY data to the master asynchronously)
    /// and says whether some came.
    fn recheck(&mut self) -> bool;
}

/// What one batch did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Batch {
    /// Bytes read and parsed.
    pub(crate) bytes: usize,
    /// The stream ended (EOF, or EIO once the slave closed).
    pub(crate) eof: bool,
    /// The pending synchronized-update deadline after the last parse; only
    /// meaningful when `bytes > 0`.
    pub(crate) deadline: Option<Instant>,
}

/// The emulator side of a reader: parses output and tells the sink.
pub(crate) struct Feeder {
    pub(crate) id: TerminalId,
    pub(crate) state: SharedTerm,
    pub(crate) sink: Arc<dyn TerminalSink>,
    pub(crate) writer_tx: Sender<WriterMsg>,
    pub(crate) pending_reply: Arc<AtomicUsize>,
}

/// What the reader does once the child has been seen to exit.
enum AfterExit {
    /// Read another batch.
    Drain,
    /// Stop reading; the exit is reported.
    Finish,
}

/// Decides whether to keep reading after the child exited. `recheck` waits
/// briefly for late output and is asked only when the PTY reads empty.
fn after_exit(pty_ready: bool, drained: usize, recheck: impl FnOnce() -> bool) -> AfterExit {
    if drained >= EXIT_DRAIN_LIMIT {
        return AfterExit::Finish;
    }
    if pty_ready || recheck() {
        AfterExit::Drain
    } else {
        AfterExit::Finish
    }
}

impl Feeder {
    /// A scheme change follows any replies for the preceding batch and
    /// uses the same bounded queue as a query from the program.
    pub(crate) fn apply_colors(&self) {
        if let Some(colors) = self.state.take_colors() {
            if let Some(reply) = self.state.with(|s| s.set_colors(colors)) {
                self.queue_replies(&reply);
            }
            self.sink.damaged(self.id);
        }
    }

    /// Sends the size report a resize owes a program with mode 2048 on. Only the reader queues replies, so the
    /// report follows those of the preceding batch, which may hold the old size. A resize holds the terminal's lock
    /// until the PTY has the new size, so the program is never told of it early. A report the queue has no room for
    /// stays owed.
    pub(crate) fn report_size(&self) {
        let report = self.state.with(TermState::take_size_report);
        if let Some(report) = report
            && !self.queue_replies(&report)
        {
            self.state.with(TermState::request_size_report);
        }
    }

    /// The reader's loop: reads batches until the stream ends, the child has
    /// exited and its output is drained, or a wait fails. Never writes to the
    /// PTY itself.
    ///
    /// Before each wait, so between batches, it passes `gate`: while the
    /// terminal is paused it parks there, and reads nothing until resumed
    /// (see `gate`). A woken wait goes back to the gate.
    ///
    /// Wait for the earlier of the foreground check and the synchronized
    /// update deadline. Only an expired update flushes and signals damage.
    /// Steady output ends an overdue update in the parser itself.
    pub(crate) fn run(&self, src: &mut impl Source, gate: &Gate) -> End {
        let mut buf = vec![0u8; BATCH];
        let mut events = EventBatch::new();
        let mut elsewhere = Elsewhere::default();
        // Pending synchronized-update deadline, read under the same lock that fed.
        let mut deadline = self.state.with(|s| {
            elsewhere.pending = s.take_pending_elsewhere();
            s.sync_deadline()
        });
        // Output still drained after the child has been seen to exit.
        let mut drained = 0usize;
        loop {
            if gate.is_paused() {
                // Publish before acknowledging the pause. Keep our own copy in case the upgrade
                // aborts. No terminal lock is held while parked.
                self.state
                    .with(|s| s.set_pending_elsewhere(elsewhere.pending));
                gate.pass();
                self.state.with(|s| s.set_pending_elsewhere(false));
            }
            self.apply_colors();
            self.report_size();
            let timeout = deadline
                .into_iter()
                .chain(elsewhere.next_look())
                .min()
                .map(|d| d.saturating_duration_since(src.now()));
            let (pty, child) = match src.wait(timeout) {
                Wait::Ready { pty, child } => (pty, child),
                Wait::Woken => continue,
                Wait::TimedOut => {
                    let now = src.now();
                    if deadline.is_some_and(|d| d <= now) {
                        deadline = self.state.with(|s| {
                            s.flush_sync();
                            s.sync_deadline()
                        });
                        self.sink.damaged(self.id);
                    }
                    if elsewhere.next_look().is_some_and(|d| d <= now) {
                        elsewhere.look(src);
                    }
                    continue;
                }
                Wait::Failed(e) => return End::WaitFailed(e),
            };
            if child {
                let next = after_exit(pty, drained, || src.recheck());
                if matches!(next, AfterExit::Finish) {
                    return End::ChildExited;
                }
            }
            let batch = self.batch(src, &mut elsewhere, &mut buf, &mut events);
            if child {
                drained += batch.bytes;
            }
            if batch.bytes > 0 {
                deadline = batch.deadline;
            }
            if batch.eof {
                return End::Eof;
            }
        }
    }

    /// One batch (ADR-0060): read once (`src` is readable) and parse that read
    /// under the state lock; read and parse again while more is immediately
    /// available, up to [`BATCH`] bytes. Then route the batch's events and
    /// replies and signal damage once.
    ///
    /// `events` is cleared first, and every read of the batch is fed into it,
    /// so its bounds hold for the whole batch whatever the reads.
    ///
    /// Parsing each read at once lets the program refill the PTY while we
    /// parse; reading everything first left the parser idle while the reader
    /// paced itself to the kernel's PTY delivery.
    /// The lock is taken per read, so a session snapshot can come in between.
    pub(crate) fn batch(
        &self,
        src: &mut impl Source,
        elsewhere: &mut Elsewhere,
        buf: &mut [u8],
        events: &mut EventBatch,
    ) -> Batch {
        events.clear();
        let remote = elsewhere.batch(src);
        let mut out = Batch {
            bytes: 0,
            eof: false,
            deadline: None,
        };
        while out.bytes < BATCH {
            if out.bytes > 0 && !src.ready() {
                break;
            }
            let want = buf.len().min(BATCH - out.bytes);
            let n = match src.read(&mut buf[..want]) {
                Ok(0) => {
                    out.eof = true;
                    break;
                }
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                // The readiness raced: nothing to read after all. Back to waiting.
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    // EIO is the normal "slave closed" signal on Linux.
                    tracing::debug!(terminal = self.id.get(), error = %e, "pty read ended");
                    out.eof = true;
                    break;
                }
            };
            out.bytes += n;
            let now = src.now();
            out.deadline = self.state.with(|s| {
                if out.bytes == n {
                    s.set_elsewhere(remote);
                }
                s.feed(&buf[..n], now, events);
                s.sync_deadline()
            });
        }
        if out.bytes > 0 {
            self.route(events);
            self.sink.damaged(self.id);
            elsewhere.finished(src.now());
        }
        out
    }

    /// Sends the batch's replies to the writer as one message and its events
    /// to the sink, and logs once what the bounds dropped. The count includes
    /// a bell, title or working directory replaced by a later one of its kind,
    /// and a status report a later one supersedes ([`EventBatch::dropped`]).
    fn route(&self, batch: &mut EventBatch) {
        let queue_full = !batch.replies().is_empty() && !self.queue_replies(batch.replies());
        let events: Vec<TermEvent> = batch.drain_events().collect();
        if !events.is_empty() {
            self.sink.events(self.id, events);
        }
        if batch.dropped() > 0 || queue_full {
            tracing::debug!(
                terminal = self.id.get(),
                dropped = batch.dropped(),
                queue_full,
                "dropped terminal events or replies over their bounds \
                 (a bell, title, working directory or status report replaced by a later one counts)"
            );
        }
    }

    /// Queues a batch's reply bytes for the writer unless they would take the
    /// pending replies past [`MAX_PENDING_REPLY_BYTES`] (a program flooding
    /// queries without reading stdin would otherwise grow memory without
    /// bound). Whole or not at all, so no reply is cut. `false` when dropped.
    fn queue_replies(&self, bytes: &[u8]) -> bool {
        let len = bytes.len();
        if self.pending_reply.load(Ordering::Relaxed) + len > MAX_PENDING_REPLY_BYTES {
            return false;
        }
        self.pending_reply.fetch_add(len, Ordering::Relaxed);
        if self
            .writer_tx
            .send(WriterMsg::Reply(bytes.to_vec()))
            .is_err()
        {
            self.pending_reply.fetch_sub(len, Ordering::Relaxed);
        }
        true
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)] // test code may expect on channel and thread results
mod tests;
