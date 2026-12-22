use std::collections::VecDeque;

use crossbeam_channel::{Receiver, Sender, unbounded};

use parking_lot::Mutex;
use witty_term::{DamageKind, TermState};

use super::*;
use crate::gate::PAUSE_WAIT;

mod elsewhere;
mod modes;

#[derive(Default)]
struct CountingSink {
    damaged: AtomicUsize,
    events: Mutex<Vec<TermEvent>>,
}

impl TerminalSink for CountingSink {
    fn damaged(&self, _t: TerminalId) {
        self.damaged.fetch_add(1, Ordering::SeqCst);
    }
    fn events(&self, _t: TerminalId, ev: Vec<TermEvent>) {
        self.events.lock().extend(ev);
    }
    fn exited(&self, _t: TerminalId, _code: Option<i32>) {}
}

/// What the scripted wait answers; output is queued for the reads.
enum Answer {
    /// Output is readable.
    Output(&'static [u8]),
    Chunks(Vec<Vec<u8>>),
    /// The child exited; this output (if any) is still readable.
    Exited(&'static [u8]),
    /// The child exited and the PTY looks readable, but nothing is
    /// queued: the read would block.
    ExitedNothingQueued,
    /// The timeout passed.
    TimedOut,
    /// The stream ends: the PTY is readable and reads 0.
    End,
    /// Output looks readable, but the read would block (a raced readiness).
    Spurious,
    /// The wait itself failed.
    Failed,
    /// The reader's waker was woken (a pause asked for it).
    Woken,
    /// Tell the test this wait started, then wait for the pause to wake the reader.
    AwaitPause(Sender<()>, Receiver<()>),
}

/// One scripted wait: it returns at `start + at` with `answer`.
struct Step {
    at: Duration,
    answer: Answer,
    /// Before answering, a session takes the damage at the new time, as
    /// the server's snapshot does between the reader's waits.
    session_takes: bool,
    program: Option<(Front, bool)>,
}

fn step(at_ms: u64, answer: Answer) -> Step {
    Step {
        at: Duration::from_millis(at_ms),
        answer,
        session_takes: false,
        program: None,
    }
}

/// Plays back chunks: each read returns the next chunk (`Ok(0)` once
/// they run out, if `eof`), and `ready` says whether one is left.
/// Every read first checks that the state is not locked across reads
/// and, for short plain-text scripts (`check`), that every earlier chunk
/// is already on screen, i.e. was parsed before this read.
///
/// Each wait records its timeout, moves the time to the next step's and
/// answers it; a wait past the last step panics, so a loop that spins
/// fails. The time is a value the test controls.
struct Script {
    chunks: VecDeque<Vec<u8>>,
    /// Reads that report `WouldBlock` once the chunks run out, before any EOF.
    would_block: usize,
    interruptions: usize,
    eof: bool,
    reads: usize,
    state: SharedTerm,
    check: bool,
    fed: String,
    steps: VecDeque<Step>,
    start: Instant,
    now: Instant,
    timeouts: Vec<Option<Duration>>,
    rechecks: usize,
    program: Option<(Front, bool)>,
    names: usize,
    sink: Arc<CountingSink>,
    signals: Vec<usize>,
}

impl Source for Script {
    fn front(&mut self) -> Option<Front> {
        assert!(self.state.try_lock_for(Duration::ZERO).is_some());
        self.program.map(|(front, _)| front)
    }
    fn is_elsewhere(&mut self, pid: u32) -> bool {
        assert!(self.state.try_lock_for(Duration::ZERO).is_some());
        self.names += 1;
        let (front, remote) = self.program.expect("foreground");
        assert_eq!(front.pid, pid);
        remote
    }
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let s = self
            .state
            .try_lock_for(Duration::ZERO)
            .expect("state unlocked between reads");
        let screen = s.viewport_text();
        assert!(
            !self.check || screen.contains(self.fed.trim_end()),
            "read {} before {:?} was parsed; screen {screen:?}",
            self.reads,
            self.fed
        );
        drop(s);
        self.reads += 1;
        if self.interruptions > 0 {
            self.interruptions -= 1;
            return Err(io::ErrorKind::Interrupted.into());
        }
        match self.chunks.pop_front() {
            Some(mut c) => {
                // A short read when `buf` is smaller; the rest stays queued.
                let n = c.len().min(buf.len());
                let rest = c.split_off(n);
                if !rest.is_empty() {
                    self.chunks.push_front(rest);
                }
                buf[..n].copy_from_slice(&c);
                self.fed.push_str(&String::from_utf8_lossy(&c));
                Ok(n)
            }
            None if self.would_block > 0 => {
                self.would_block -= 1;
                Err(io::ErrorKind::WouldBlock.into())
            }
            None if self.eof => Ok(0),
            None => panic!("read would block"),
        }
    }

    fn ready(&mut self) -> bool {
        !self.chunks.is_empty() || self.would_block > 0 || self.eof
    }

    fn wait(&mut self, timeout: Option<Duration>) -> Wait {
        assert!(
            self.state.try_lock_for(Duration::ZERO).is_some(),
            "state unlocked while waiting"
        );
        self.signals.push(self.sink.damaged.load(Ordering::SeqCst));
        self.timeouts.push(timeout);
        let step = self
            .steps
            .pop_front()
            .unwrap_or_else(|| panic!("wait {} was not scripted", self.timeouts.len()));
        self.now = self.start + step.at;
        if step.session_takes {
            let now = self.now;
            let _ = self.state.with(|s| s.take_damage(now, &mut Vec::new()));
        }
        self.program = step.program;
        match step.answer {
            Answer::Chunks(chunks) => {
                self.chunks.extend(chunks);
                Wait::Ready {
                    pty: true,
                    child: false,
                }
            }
            Answer::Output(b) => {
                self.chunks.push_back(b.to_vec());
                Wait::Ready {
                    pty: true,
                    child: false,
                }
            }
            Answer::Exited(b) => {
                if !b.is_empty() {
                    self.chunks.push_back(b.to_vec());
                }
                Wait::Ready {
                    pty: !b.is_empty(),
                    child: true,
                }
            }
            Answer::ExitedNothingQueued => {
                self.would_block += 1;
                Wait::Ready {
                    pty: true,
                    child: true,
                }
            }
            Answer::TimedOut => Wait::TimedOut,
            Answer::End => {
                self.eof = true;
                Wait::Ready {
                    pty: true,
                    child: false,
                }
            }
            Answer::Spurious => {
                self.would_block += 1;
                Wait::Ready {
                    pty: true,
                    child: false,
                }
            }
            Answer::Failed => Wait::Failed(io::Error::other("scripted wait failure")),
            Answer::Woken => Wait::Woken,
            Answer::AwaitPause(waiting, wake) => {
                waiting.send(()).unwrap();
                wake.recv_timeout(PATIENCE)
                    .expect("the pause wakes the reader");
                Wait::Woken
            }
        }
    }

    fn now(&self) -> Instant {
        self.now
    }

    fn recheck(&mut self) -> bool {
        self.rechecks += 1;
        false
    }
}

struct Fixture {
    feeder: Feeder,
    sink: Arc<CountingSink>,
    replies: Receiver<WriterMsg>,
    buf: Vec<u8>,
    events: EventBatch,
    elsewhere: Elsewhere,
}

fn fixture() -> Fixture {
    let sink = Arc::new(CountingSink::default());
    let (writer_tx, replies) = unbounded();
    Fixture {
        feeder: Feeder {
            id: TerminalId::from(1),
            state: SharedTerm::new(TermState::new(80, 24, 100)),
            sink: Arc::clone(&sink) as Arc<dyn TerminalSink>,
            writer_tx,
            pending_reply: Arc::new(AtomicUsize::new(0)),
        },
        sink,
        replies,
        buf: vec![0; BATCH],
        events: EventBatch::new(),
        elsewhere: Elsewhere::default(),
    }
}

impl Fixture {
    fn script(&self, chunks: &[&[u8]], eof: bool) -> Script {
        let plain = chunks
            .iter()
            .flat_map(|c| c.iter())
            .all(|&b| b == b' ' || b.is_ascii_graphic());
        let short = chunks.iter().map(|c| c.len()).sum::<usize>() < 80;
        let start = Instant::now();
        Script {
            chunks: chunks.iter().map(|c| c.to_vec()).collect(),
            would_block: 0,
            interruptions: 0,
            eof,
            reads: 0,
            state: self.feeder.state.clone(),
            check: plain && short,
            fed: String::new(),
            steps: VecDeque::new(),
            start,
            now: start,
            timeouts: Vec::new(),
            rechecks: 0,
            program: None,
            names: 0,
            sink: self.sink.clone(),
            signals: Vec::new(),
        }
    }

    /// A script for the reader's loop: nothing is readable until a wait
    /// answers.
    fn waits(&self, steps: Vec<Step>) -> Script {
        let mut src = self.script(&[], false);
        src.check = false;
        src.steps = steps.into();
        src
    }

    fn batch(&mut self, src: &mut Script) -> Batch {
        self.feeder
            .batch(src, &mut self.elsewhere, &mut self.buf, &mut self.events)
    }

    fn run(&self, src: &mut Script) -> End {
        self.feeder.run(src, &Gate::new(false))
    }

    fn damaged(&self) -> usize {
        self.sink.damaged.load(Ordering::SeqCst)
    }

    /// What a session's damage take at `at` reports.
    fn take(&self, at: Instant) -> DamageKind {
        self.feeder
            .state
            .with(|s| s.take_damage(at, &mut Vec::new()))
    }

    fn screen(&self) -> String {
        self.feeder.state.with(|s| s.viewport_text())
    }
}

#[test]
fn each_read_is_parsed_before_the_next_and_damage_is_signalled_once() {
    let mut f = fixture();
    let mut src = f.script(&[b"one ", b"two ", b"three"], false);
    let b = f.batch(&mut src);
    assert_eq!(src.reads, 3);
    assert_eq!(b.bytes, 13);
    assert!(!b.eof);
    assert!(f.screen().starts_with("one two three"), "{}", f.screen());
    assert_eq!(f.sink.damaged.load(Ordering::SeqCst), 1);
}

#[test]
fn an_interrupted_read_retries_in_the_same_batch() {
    let mut f = fixture();
    let mut src = f.script(&[b"ready"], false);
    src.interruptions = 2;
    let batch = f.batch(&mut src);
    assert_eq!(src.reads, 3);
    assert!(!batch.eof);
    assert_eq!(batch.bytes, 5);
    assert!(f.screen().starts_with("ready"));
    assert_eq!(f.damaged(), 1);
}

#[test]
fn events_and_replies_from_every_read_are_routed_once_per_batch() {
    let mut f = fixture();
    // A title in the first read, a cursor-position query in the second.
    let mut src = f.script(&[b"\x1b]2;hi\x07a", b"b\x1b[6n"], false);
    f.batch(&mut src);
    assert_eq!(*f.sink.events.lock(), vec![TermEvent::Title("hi".into())]);
    match f.replies.try_recv() {
        Ok(WriterMsg::Reply(r)) => assert_eq!(r, b"\x1b[1;3R"),
        _ => panic!("expected one DSR reply"),
    }
    assert!(f.replies.try_recv().is_err());
    assert_eq!(f.sink.damaged.load(Ordering::SeqCst), 1);
}

#[test]
fn a_batch_ends_when_nothing_more_is_ready() {
    let mut f = fixture();
    let mut src = f.script(&[b"a"], false);
    assert_eq!(f.batch(&mut src).bytes, 1);
    src.chunks.push_back(b"b".to_vec());
    assert_eq!(f.batch(&mut src).bytes, 1);
    assert_eq!(f.sink.damaged.load(Ordering::SeqCst), 2);
    assert!(f.screen().starts_with("ab"), "{}", f.screen());
}

#[test]
fn a_batch_ends_at_the_byte_budget() {
    let mut f = fixture();
    let chunk = vec![b'x'; BATCH / 2 + 1];
    let mut src = f.script(&[&chunk, &chunk, &chunk], false);
    let b = f.batch(&mut src);
    assert_eq!(b.bytes, BATCH, "a batch never exceeds the budget");
    assert_eq!(f.batch(&mut src).bytes, 3 * chunk.len() - BATCH);
    assert_eq!(f.sink.damaged.load(Ordering::SeqCst), 2);
}

#[test]
fn eof_ends_the_batch_after_parsing_what_came_before() {
    let mut f = fixture();
    let mut src = f.script(&[b"bye"], true);
    let b = f.batch(&mut src);
    assert_eq!((b.bytes, b.eof), (3, true));
    assert!(f.screen().starts_with("bye"));
    assert_eq!(f.sink.damaged.load(Ordering::SeqCst), 1);
}

#[test]
fn a_read_that_would_block_ends_the_batch_but_not_the_stream() {
    let mut f = fixture();
    // EOF is scripted after the read that would block, which ends the batch first.
    let mut src = f.script(&[b"a"], true);
    src.would_block = 1;
    let b = f.batch(&mut src);
    assert_eq!((b.bytes, b.eof), (1, false));
    assert_eq!(src.reads, 2);
    assert!(f.screen().starts_with('a'), "{}", f.screen());
    assert_eq!(f.damaged(), 1);
}

#[test]
fn a_raced_readiness_goes_back_to_waiting() {
    let f = fixture();
    let mut src = f.waits(vec![
        step(0, Answer::Spurious),
        step(10, Answer::Output(b"data")),
        step(20, Answer::End),
    ]);
    assert!(matches!(f.run(&mut src), End::Eof));
    assert_eq!(src.reads, 3, "the read that would block, the data, the EOF");
    assert_eq!(src.timeouts.len(), 3);
    assert!(f.screen().starts_with("data"), "{}", f.screen());
    assert_eq!(f.damaged(), 1, "the empty batch signals nothing");
}

#[test]
fn eof_with_nothing_read_signals_nothing() {
    let mut f = fixture();
    let mut src = f.script(&[], true);
    let b = f.batch(&mut src);
    assert_eq!((b.bytes, b.eof), (0, true));
    assert_eq!(f.sink.damaged.load(Ordering::SeqCst), 0);
}

#[test]
fn the_sync_deadline_comes_from_the_last_parse() {
    let mut f = fixture();
    // Begin a synchronized update (mode 2026) in the second read.
    let mut src = f.script(&[b"a", b"\x1b[?2026h"], false);
    let b = f.batch(&mut src);
    assert!(b.deadline.is_some());
}

const BEGIN: &[u8] = b"\x1b[?2026h";
const SECOND: Duration = Duration::from_secs(1);

#[test]
fn a_wait_that_times_out_releases_the_update_and_signals_damage() {
    let f = fixture();
    let mut src = f.waits(vec![
        step(0, Answer::Output(b"\x1b[?2026hheld")),
        step(1000, Answer::TimedOut),
        step(1000, Answer::End),
    ]);
    assert!(matches!(f.run(&mut src), End::Eof));
    assert_eq!(f.damaged(), 2, "one for the batch, one for the timeout");
    assert_eq!(src.timeouts, vec![None, Some(SECOND), None]);
    assert_eq!(f.feeder.state.with(|s| s.sync_deadline()), None);
    // A take before the old deadline shows the frame: the hold was released.
    assert_ne!(f.take(src.start), DamageKind::None);
}

#[test]
fn steady_output_past_the_deadline_is_released_without_a_timeout() {
    let f = fixture();
    let mut src = f.waits(vec![
        step(0, Answer::Output(b"\x1b[?2026hframe")),
        step(600, Answer::Output(b" more")),
        step(1200, Answer::Output(b" more")),
        step(1800, Answer::End),
    ]);
    assert!(matches!(f.run(&mut src), End::Eof));
    assert_eq!(f.damaged(), 3, "one per batch, no timeout");
    assert_eq!(
        src.timeouts,
        vec![None, Some(SECOND), Some(Duration::from_millis(400)), None],
        "the batch at 1.2 s released the hold"
    );
    assert_eq!(f.feeder.state.with(|s| s.sync_deadline()), None);
    assert_ne!(f.take(src.start), DamageKind::None);
}

#[test]
fn no_pending_update_means_a_wait_without_a_timeout() {
    let f = fixture();
    let mut src = f.waits(vec![
        step(0, Answer::Output(b"hello")),
        // An update that ends in the same output leaves nothing pending.
        step(10, Answer::Output(b"\x1b[?2026h world\x1b[?2026l")),
        step(5000, Answer::End),
    ]);
    assert!(matches!(f.run(&mut src), End::Eof));
    assert_eq!(src.timeouts, vec![None, None, None]);
    assert_eq!(f.damaged(), 2);
}

#[test]
fn a_timeout_after_the_deadline_was_cleared_waits_without_a_timeout() {
    let f = fixture();
    let mut src = f.waits(vec![
        step(0, Answer::Output(b"\x1b[?2026hheld")),
        // A session's take past the deadline ends the hold before the
        // reader's wait times out.
        Step {
            session_takes: true,
            ..step(1000, Answer::TimedOut)
        },
        step(3000, Answer::End),
    ]);
    assert!(matches!(f.run(&mut src), End::Eof));
    assert_eq!(src.timeouts, vec![None, Some(SECOND), None]);
    assert_eq!(f.damaged(), 2);
}

#[test]
fn a_deadline_already_past_at_the_first_wait_is_released_at_once() {
    let f = fixture();
    let mut src = f.waits(vec![step(5000, Answer::TimedOut), step(5000, Answer::End)]);
    // The update began 2 s before the reader's first wait: its deadline
    // passed a second ago.
    src.now = src.start + Duration::from_secs(2);
    f.feeder
        .state
        .with(|s| s.feed(BEGIN, src.start, &mut EventBatch::new()));
    assert!(matches!(f.run(&mut src), End::Eof));
    assert_eq!(src.timeouts, vec![Some(Duration::ZERO), None]);
    assert_eq!(f.damaged(), 1);
    assert_eq!(f.feeder.state.with(|s| s.sync_deadline()), None);
}

#[test]
fn the_child_exiting_during_a_held_update_drains_and_ends() {
    let f = fixture();
    let mut src = f.waits(vec![
        step(0, Answer::Output(b"\x1b[?2026hheld")),
        step(100, Answer::Exited(b" last")),
        step(100, Answer::Exited(b"")),
    ]);
    assert!(matches!(f.run(&mut src), End::ChildExited));
    assert_eq!(src.timeouts.len(), 3);
    assert!(src.timeouts.iter().skip(1).all(Option::is_some));
    assert_eq!(src.rechecks, 1, "asked only once the PTY read empty");
    assert_eq!(f.damaged(), 2);
    assert!(f.screen().starts_with("held last"), "{}", f.screen());
}

#[test]
fn output_after_the_exit_is_drained_across_batches_up_to_the_limit() {
    let f = fixture();
    // One batch per wait: each chunk is a whole batch.
    let full: &'static [u8] = vec![b'x'; BATCH].leak();
    let mut src = f.waits(vec![
        step(0, Answer::Output(b"before")),
        step(10, Answer::Exited(full)),
        step(10, Answer::Exited(full)),
        step(10, Answer::Exited(full)),
        step(10, Answer::Exited(full)),
        // The limit is reached: this output is never read.
        step(10, Answer::Exited(b"after")),
    ]);
    assert_eq!(EXIT_DRAIN_LIMIT, 4 * BATCH);
    assert!(matches!(f.run(&mut src), End::ChildExited));
    assert_eq!(src.reads, 1 + 4, "one read per batch, none past the limit");
    assert_eq!(src.chunks, [b"after".to_vec()]);
    assert_eq!(src.rechecks, 0, "readable output never asks for a recheck");
    assert_eq!(f.damaged(), 1 + 4);
}

#[test]
fn exit_with_late_output_is_drained() {
    assert!(matches!(after_exit(false, 0, || true), AfterExit::Drain));
}

#[test]
fn exit_without_output_finishes_after_recheck() {
    let mut asked = false;
    assert!(matches!(
        after_exit(false, 0, || {
            asked = true;
            false
        }),
        AfterExit::Finish
    ));
    assert!(asked);
}

#[test]
fn an_exit_with_a_readable_pty_and_nothing_queued_ends_after_the_recheck() {
    let f = fixture();
    let mut src = f.waits(vec![
        step(0, Answer::ExitedNothingQueued),
        // The child's exit stays visible; the PTY now reads empty.
        step(10, Answer::Exited(b"")),
    ]);
    assert!(matches!(f.run(&mut src), End::ChildExited));
    assert_eq!(src.reads, 1, "the read that would block, then none");
    assert_eq!(src.timeouts.len(), 2);
    assert_eq!(src.rechecks, 1, "asked once the PTY read empty");
    assert_eq!(f.damaged(), 0, "nothing was parsed");
}

#[test]
fn drain_limit_wins_without_recheck() {
    assert!(matches!(
        after_exit(true, EXIT_DRAIN_LIMIT, || panic!("no recheck")),
        AfterExit::Finish
    ));
}

const DA1: &[u8] = b"\x1b[?62;4;22c";

/// The writer's queue, oldest first, without writing it.
fn queued(f: &Fixture) -> Vec<WriterMsg> {
    f.replies.try_iter().collect()
}

fn reply_bytes(msg: &WriterMsg) -> &[u8] {
    match msg {
        WriterMsg::Reply(r) => r,
        WriterMsg::Input(_) => panic!("expected a reply, got input"),
    }
}

#[test]
fn a_megabyte_of_bells_reaches_the_sink_as_one_event() {
    let mut f = fixture();
    let bells = vec![0x07; BATCH];
    let mut src = f.script(&[&bells], false);
    assert_eq!(f.batch(&mut src).bytes, BATCH);
    let events = f.sink.events.lock();
    assert_eq!(
        (events.len(), events.first()),
        (1, Some(&TermEvent::Bell)),
        "events"
    );
    assert_eq!(f.events.dropped(), BATCH - 1);
}

#[test]
fn bounds_span_the_reads_of_one_batch() {
    let mut f = fixture();
    let queries = b"\x1b[c".repeat(1000);
    let mut reads: Vec<&[u8]> = vec![b"\x07"; 4096];
    reads.extend(std::iter::repeat_n(b"\x1b]133;A\x07".as_slice(), 65));
    reads.extend([queries.as_slice(), queries.as_slice()]);
    let mut src = f.script(&reads, false);
    f.batch(&mut src);
    assert_eq!(src.reads, 4096 + 65 + 2, "one batch");
    let prompt = TermEvent::Shell(witty_core::ShellMark {
        kind: witty_core::MarkKind::PromptStart,
        nonce: None,
    });
    let mut want = vec![TermEvent::Bell];
    want.extend(std::iter::repeat_n(
        prompt,
        witty_term::MAX_BATCH_SHELL_MARKS,
    ));
    assert_eq!(*f.sink.events.lock(), want);
    let msgs = queued(&f);
    assert_eq!(msgs.len(), 1, "one reply message per batch");
    assert_eq!(reply_bytes(&msgs[0]), DA1.repeat(1489));
    // The next batch starts with its own bounds.
    src.chunks.push_back(b"\x07".to_vec());
    f.batch(&mut src);
    assert_eq!(f.sink.events.lock().last(), Some(&TermEvent::Bell));
    assert_eq!(f.sink.events.lock().len(), want.len() + 1);
}

/// One batch of 2000 DA1 queries: 1489 answers (16379 bytes) fit its budget.
fn query_flood(f: &mut Fixture) {
    let flood = b"\x1b[c".repeat(2000);
    let mut src = f.script(&[&flood], false);
    f.batch(&mut src);
}

#[test]
fn a_query_flood_stays_under_the_pending_cap() {
    // Nothing drains the writer's channel, as when the program never reads its input.
    let mut f = fixture();
    for _ in 0..6 {
        query_flood(&mut f);
        let pending = f.feeder.pending_reply.load(Ordering::Relaxed);
        assert!(
            pending <= MAX_PENDING_REPLY_BYTES,
            "{pending} bytes pending"
        );
    }
    let msgs = queued(&f);
    assert_eq!(msgs.len(), MAX_PENDING_REPLY_BYTES / (1489 * DA1.len()));
    for msg in &msgs {
        assert_eq!(reply_bytes(msg), DA1.repeat(1489), "whole replies");
    }
    assert_eq!(
        f.feeder.pending_reply.load(Ordering::Relaxed),
        msgs.iter().map(|m| reply_bytes(m).len()).sum::<usize>()
    );
}

#[test]
fn input_is_queued_while_replies_are_dropped() {
    let mut f = fixture();
    for _ in 0..5 {
        query_flood(&mut f);
    }
    let pending = f.feeder.pending_reply.load(Ordering::Relaxed);
    // User input goes on the writer's channel as `TerminalHandle::write` sends it.
    f.feeder
        .writer_tx
        .send(WriterMsg::Input(b"ls\r".to_vec()))
        .expect("the writer's channel is open");
    query_flood(&mut f);
    assert_eq!(
        f.feeder.pending_reply.load(Ordering::Relaxed),
        pending,
        "replies are dropped and input is not counted"
    );
    let msgs = queued(&f);
    assert_eq!(msgs.len(), 4 + 1);
    assert!(matches!(&msgs[4], WriterMsg::Input(b) if b == b"ls\r"));
    // Once the writer drains the queue, the next batch's replies are queued again.
    f.feeder.pending_reply.store(0, Ordering::Relaxed);
    query_flood(&mut f);
    assert_eq!(queued(&f).len(), 1);
}

#[test]
fn a_notification_finished_by_the_last_byte_of_a_batch_is_delivered() {
    let mut f = fixture();
    let mut src = f.script(
        &[
            b"\x1b]99;i=1:d=0;T\x1b\\",
            b"\x1b]99;i=1:p=body;B\x1b",
            b"\\",
        ],
        false,
    );
    f.batch(&mut src);
    assert_eq!(src.reads, 3);
    let events = f.sink.events.lock();
    assert!(
        matches!(events.as_slice(), [TermEvent::Notification(n)] if n.body() == "B"),
        "{events:?}"
    );
}

#[test]
fn a_failed_wait_ends_the_loop_as_failed() {
    let f = fixture();
    let mut src = f.waits(vec![step(0, Answer::Failed)]);
    assert!(matches!(f.run(&mut src), End::WaitFailed(_)));
    assert_eq!(f.damaged(), 0);
}

#[test]
fn a_failed_wait_during_a_held_update_ends_the_loop_as_failed() {
    let f = fixture();
    let mut src = f.waits(vec![
        step(0, Answer::Output(b"\x1b[?2026hheld")),
        step(10, Answer::Failed),
    ]);
    assert!(matches!(f.run(&mut src), End::WaitFailed(_)));
    assert_eq!(src.timeouts.len(), 2);
    // The reader does not release the update on its way out: the held content stays held
    // (a session's take shows nothing new) until its deadline passes or the terminal ends.
    assert!(f.feeder.state.with(|s| s.sync_deadline()).is_some());
    assert_eq!(
        f.take(src.start + Duration::from_millis(10)),
        DamageKind::None
    );
    assert_eq!(f.damaged(), 1, "only the batch signalled damage");
}

#[test]
fn a_woken_wait_reads_nothing_and_waits_again() {
    let f = fixture();
    let mut src = f.waits(vec![step(0, Answer::Woken), step(0, Answer::End)]);
    assert!(matches!(f.run(&mut src), End::Eof));
    assert_eq!(src.timeouts.len(), 2);
    assert_eq!(src.reads, 1, "only the read that saw the end");
    assert_eq!(f.damaged(), 0);
}

/// How long a test waits for another thread before failing.
const PATIENCE: Duration = Duration::from_secs(10);

/// A source whose reads the test hands in one at a time: each read says it has started on `entered`, then
/// waits for its bytes on `chunks` (empty is the end of the stream). `ready` promises `more` reads.
struct Held {
    entered: Sender<()>,
    chunks: Receiver<Vec<u8>>,
    more: usize,
    waits: Arc<AtomicUsize>,
}

impl Source for Held {
    fn front(&mut self) -> Option<Front> {
        None
    }
    fn is_elsewhere(&mut self, _: u32) -> bool {
        unreachable!()
    }
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.entered.send(()).expect("the test listens");
        let chunk = self
            .chunks
            .recv()
            .expect("the test sends every read's bytes");
        buf[..chunk.len()].copy_from_slice(&chunk);
        Ok(chunk.len())
    }

    fn ready(&mut self) -> bool {
        let ready = self.more > 0;
        self.more = self.more.saturating_sub(1);
        ready
    }

    fn wait(&mut self, _timeout: Option<Duration>) -> Wait {
        self.waits.fetch_add(1, Ordering::SeqCst);
        Wait::Ready {
            pty: true,
            child: false,
        }
    }

    fn now(&self) -> Instant {
        Instant::now()
    }

    fn recheck(&mut self) -> bool {
        false
    }
}

#[test]
fn pause_waits_for_the_batch_in_flight() {
    let f = fixture();
    let gate = Gate::new(false);
    let (entered_tx, entered) = unbounded();
    let (chunk, chunks) = unbounded();
    let waits = Arc::new(AtomicUsize::new(0));
    let mut src = Held {
        entered: entered_tx,
        chunks,
        more: 1,
        waits: Arc::clone(&waits),
    };
    let (f, gate) = (&f, &gate);
    std::thread::scope(|s| {
        let reader = s.spawn(move || f.feeder.run(&mut src, gate));
        entered.recv_timeout(PATIENCE).expect("the first read");
        chunk.send(b"one ".to_vec()).expect("the reader reads");
        // The batch's second read has started: the batch is in flight.
        entered.recv_timeout(PATIENCE).expect("the second read");
        let (paused_tx, paused) = unbounded();
        s.spawn(move || {
            let parked = gate.pause(PAUSE_WAIT, || {});
            // What the batch had done by the time the pause returned.
            let seen = (f.screen(), f.damaged());
            paused_tx.send((parked, seen)).expect("the test listens");
        });
        while !gate.is_paused() {
            std::thread::yield_now();
        }
        assert!(
            paused.recv_timeout(Duration::from_millis(100)).is_err(),
            "the pause returned mid-batch"
        );
        chunk.send(b"two".to_vec()).expect("the reader reads");
        let (parked, (screen, damaged)) = paused.recv_timeout(PATIENCE).expect("the pause returns");
        assert!(parked, "the reader parked within the bound");
        // The whole batch was parsed and signalled before it parked, and it waited for nothing more.
        assert!(screen.starts_with("one two"), "{screen}");
        assert_eq!(damaged, 1);
        assert_eq!(waits.load(Ordering::SeqCst), 1);

        gate.resume();
        entered
            .recv_timeout(PATIENCE)
            .expect("a read after the resume");
        chunk.send(Vec::new()).expect("the reader reads");
        assert!(matches!(reader.join().expect("the reader"), End::Eof));
        assert_eq!(waits.load(Ordering::SeqCst), 2);
    });
}

/// The program turned mode 2048 on, and its first report was read.
fn subscribed() -> Fixture {
    let mut f = fixture();
    let mut src = f.script(&[b"\x1b[?2048h"], false);
    f.batch(&mut src);
    assert_eq!(reply_bytes(&queued(&f)[0]), b"\x1b[48;24;80;0;0t");
    f.feeder.pending_reply.store(0, Ordering::Relaxed);
    f
}

#[test]
fn the_reader_sends_the_size_report_a_resize_owes() {
    let f = subscribed();
    f.feeder.state.with(|s| s.resize(100, 30));
    let mut src = f.waits(vec![step(0, Answer::End)]);
    f.run(&mut src);
    let msgs = queued(&f);
    assert_eq!(msgs.len(), 1);
    assert_eq!(reply_bytes(&msgs[0]), b"\x1b[48;30;100;0;0t");
    assert_eq!(f.feeder.pending_reply.load(Ordering::Relaxed), 16);
}

/// The queue is full because the program does not read. It still learns its size once there is room.
#[test]
fn a_size_report_that_does_not_fit_is_owed_until_it_does() {
    let f = subscribed();
    f.feeder.state.with(|s| s.resize(100, 30));
    f.feeder
        .pending_reply
        .store(MAX_PENDING_REPLY_BYTES, Ordering::Relaxed);
    f.feeder.report_size();
    assert_eq!(queued(&f).len(), 0);
    f.feeder.pending_reply.store(0, Ordering::Relaxed);
    f.feeder.report_size();
    let msgs = queued(&f);
    assert_eq!(msgs.len(), 1);
    assert_eq!(reply_bytes(&msgs[0]), b"\x1b[48;30;100;0;0t");
}
