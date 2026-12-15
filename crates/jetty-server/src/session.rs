//! A client's session thread: owns its [`PushPacer`] and every write to its
//! socket.
//!
//! It sleeps until one of: a router message, pacing feedback from the reader,
//! a damage wake-up, or the pacer's deadline. When the pacer allows a push it
//! snapshots each dirty visible terminal under that terminal's lock, encodes
//! the rows outside the lock and writes one `TermUpdate` per terminal. All
//! updates of one push share a `seq`; the pacer counts the push once.
//!
//! With the latency trace on, the push also logs which update answered a
//! key (see `crate::latency`).
//!
//! It also answers the window's queries of its terminals' text, in the order
//! the router handed them over, a step at a time between looks at its other
//! inputs, and writes each `Synced` after the answers of the queries handed
//! over before its `Sync` (see `queries`). A close answers every query and
//! `Sync` still waiting, in order (a query empty), before the last message.
//!
//! A panic in one terminal's snapshot or encode is contained (standards §2):
//! the push skips that terminal and sends the others, the session never
//! reads it again, and the router is told once, so it stops the terminal. A
//! panic in a query step is contained the same way.
//!
//! A stuck client stalls only this thread: the router and the PTY readers
//! never wait for it. Conversely, a terminal whose PTY reader holds its lock
//! for a long batch does not hold up this client's other messages: the lock
//! is awaited in short slices, writing queued router messages in between.

use std::any::Any;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvError, Sender, select};
use jetty_core::{PushPacer, TerminalId, WindowId};
use jetty_protocol::{EncodedRow, Pos, RowBuilder, ServerMsg, TermUpdate, WireText, write_msg};
use jetty_term::ports::{SharedTerm, TermGuard};
use jetty_term::{DamageKind, RawRows, TermState, encode_rows};

use crate::client::{Control, Inbox, Latest, Outgoing, SharedStream, Shown};
use crate::damage::ClientDamage;
use crate::latency::KeyStamps;
use crate::query::{Answer, Query};
use crate::router::{RouterMsg, panic_text};
use queries::Queries;

mod queries;

/// How long one attempt to take a terminal lock waits before queued router
/// messages are written.
const LOCK_SLICE: Duration = Duration::from_millis(1);

/// A terminal this client currently shows.
struct Visible {
    id: TerminalId,
    state: SharedTerm,
    /// The next update must carry every row (newly shown, or an update was
    /// dropped).
    needs_full: bool,
    /// Whether this session consumed the terminal's damage at its last
    /// update (see `crate::damage`). Becoming the consumer forces a full
    /// update: damage the previous consumer took is not in this one.
    primary: bool,
    /// The value of `sync_releases` at this session's last snapshot of the
    /// terminal; `None` until its first, as a session that has not snapshotted
    /// the terminal is owed no released frame.
    seen_releases: Option<u64>,
    /// The row starts of the last update of the terminal this session wrote
    /// (a frame of it reached the writer): an update carries them only when
    /// they differ, or when it is full. Its buffer is swapped with the
    /// scratch's, so keeping it allocates nothing.
    sent_starts: Vec<Pos>,
}

impl Visible {
    /// After an update of this terminal went to the writer (`out`): the row
    /// starts it carried become the last sent if any of its frames was
    /// written (every frame of a split update carries the same ones), and a
    /// dropped row asks for a full update, which carries them again. The
    /// buffer not kept goes to `spare`, for the next snapshot.
    fn written(&mut self, out: &mut WriteOutcome, spare: &mut Vec<Pos>) {
        if let Some(starts) = out.row_starts.take() {
            *spare = if out.written > 0 {
                std::mem::replace(&mut self.sent_starts, starts)
            } else {
                starts
            };
        }
        if out.dropped {
            self.needs_full = true;
        }
    }
}

/// Buffers reused by every push; the encoded rows are encoded over (a one-row
/// 200x50 update took 2.60 µs instead of 5.87). Not allocation-free: each
/// frame is built in a fresh buffer by `write_msg` (a kept buffer measured
/// 1.72 µs against `write_msg`'s 1.90 on a one-row 200x50 frame, B/A 0.90, not
/// separated: too little for a new public function), and encoding allocates past
/// what the last update's rows held: a run or a row more than they had, and a
/// string per cell with zero-width characters.
struct Scratch {
    rows: Vec<u16>,
    raw: RawRows,
    builder: RowBuilder,
    encoded: Vec<EncodedRow>,
    /// Row starts: the last snapshot's when its update carried none, else a
    /// buffer recycled from an update written (see `Visible::written`).
    row_starts: Vec<Pos>,
}

impl Scratch {
    fn new() -> Self {
        Self {
            rows: Vec::new(),
            raw: RawRows::new(),
            builder: RowBuilder::new(),
            encoded: Vec::new(),
            row_starts: Vec::new(),
        }
    }
}

enum Event {
    Out(Result<Outgoing, RecvError>),
    Ctl(Result<Control, RecvError>),
    Wake,
    Timeout,
}

pub(crate) struct Session {
    window: WindowId,
    stream: SharedStream,
    /// The router's messages (workspace views coalesced).
    out: Inbox,
    ctl: Receiver<Control>,
    wake: Receiver<()>,
    damage: Arc<ClientDamage>,
    /// Pacer time is measured from here (server start).
    epoch: Instant,
    pacer: PushPacer,
    seq: u64,
    visible: Vec<Visible>,
    /// Visible terminals with damage not yet pushed.
    pending: Vec<TerminalId>,
    /// Visibility changes and exits received in the middle of a push or a
    /// query step, applied after it.
    deferred: Vec<Deferred>,
    scratch: Scratch,
    /// The latency trace's key stamps, shared with the router.
    latency: Arc<KeyStamps>,
    /// The router's inbox, for reporting a terminal whose snapshot or query
    /// step panicked.
    router: Sender<RouterMsg>,
    /// Terminals whose snapshot or query step panicked: never shown or read
    /// again (the router stops them). Pruned when the router reports the
    /// terminal's exit (`forget`).
    panicked: Vec<TerminalId>,
    /// The window's queries not yet answered.
    queries: Queries,
}

impl Session {
    #[expect(
        clippy::too_many_arguments,
        reason = "the client's channels and shared state, each stored once; a struct would only rename them"
    )]
    pub(crate) fn new(
        window: WindowId,
        stream: SharedStream,
        out: Inbox,
        ctl: Receiver<Control>,
        wake: Receiver<()>,
        damage: Arc<ClientDamage>,
        epoch: Instant,
        latency: Arc<KeyStamps>,
        router: Sender<RouterMsg>,
    ) -> Self {
        Self {
            window,
            stream,
            out,
            ctl,
            wake,
            damage,
            epoch,
            pacer: PushPacer::new(),
            seq: 0,
            visible: Vec::new(),
            pending: Vec::new(),
            deferred: Vec::new(),
            scratch: Scratch::new(),
            latency,
            router,
            panicked: Vec::new(),
            queries: Queries::new(),
        }
    }

    /// Runs until the reader or the router lets go of this client, or a write
    /// fails. Dropping the session (also on panic) shuts the socket down, so
    /// the reader ends and the router forgets the client.
    pub(crate) fn run(mut self) {
        let _span = tracing::info_span!("client", window = self.window.get()).entered();
        loop {
            for change in std::mem::take(&mut self.deferred) {
                match change {
                    Deferred::Show(list) => self.show(list),
                    Deferred::Forget(t) => self.forget(t),
                }
            }
            self.collect_damage();
            let now = self.epoch.elapsed();
            let wait = self.wait_time(now);
            let result = if wait == Some(Duration::ZERO) {
                self.push(now).map(|()| true)
            } else if self.queries.is_empty() {
                let event = self.next_event(wait);
                self.handle(event)
            } else {
                // Queries wait: the events ready now (at least one look,
                // without sleeping), then one query step.
                self.turn_with(&mut Query::step)
            };
            match result {
                Ok(true) => {}
                Ok(false) => break,
                Err(e) => {
                    tracing::debug!(error = %e, "client write failed");
                    break;
                }
            }
        }
        tracing::debug!("session ended");
    }

    /// One turn while queries wait: handles every event ready now (in arrival
    /// order, query hand-overs joining the queue in order), then takes one
    /// query step. The drain handles at most as many events as were queued at
    /// the look, so a window flooding messages cannot starve its own query:
    /// what arrives meanwhile waits for the next turn. It looks at least once
    /// even with nothing queued: a disconnected channel counts no events but is
    /// ready, so a reader or router that let go is seen while queries run.
    /// `Ok(false)` once the reader or the router has let go of this client.
    fn turn_with(
        &mut self,
        step: &mut impl FnMut(&mut Query, &TermState) -> Option<Answer>,
    ) -> io::Result<bool> {
        // Messages, controls and wake signals ready now, and one look for a
        // disconnect, which `len` does not count.
        let mut ready = (self.out.rx.len() + self.ctl.len() + self.wake.len()).max(1);
        while ready > 0 {
            ready -= 1;
            match self.next_event(Some(Duration::ZERO)) {
                Event::Timeout => break,
                event => {
                    if !self.handle(event)? {
                        return Ok(false);
                    }
                }
            }
        }
        self.query_step_with(step).map(|()| true)
    }

    /// Acts on one event. `Ok(false)` once the reader or the router has let
    /// go of this client.
    fn handle(&mut self, event: Event) -> io::Result<bool> {
        match event {
            Event::Out(Ok(Outgoing::Msg(m))) => {
                self.out.latest.uncount(&m);
                write_or_drop(&mut self.stream, &m)?;
            }
            Event::Out(Ok(Outgoing::Close(m))) => {
                return Err(closing(
                    &mut self.stream,
                    &mut self.queries,
                    &self.out.latest,
                    &m,
                ));
            }
            Event::Out(Ok(Outgoing::Latest)) => write_latest(&mut self.stream, &self.out.latest)?,
            Event::Out(Ok(Outgoing::Show(list))) => {
                self.out.latest.uncount_show(list.len());
                self.show(list);
            }
            Event::Out(Ok(Outgoing::Forget(t))) => self.forget(t),
            Event::Out(Ok(Outgoing::Query(q))) => {
                self.queries.arrive(q, &mut self.stream, &self.out.latest)?;
            }
            Event::Out(Ok(Outgoing::Sync(id))) => {
                self.queries.sync(id, &mut self.stream, &self.out.latest)?;
            }
            Event::Ctl(Ok(Control::Pace(hz))) => self.pacer.set_refresh_hz(hz),
            Event::Ctl(Ok(Control::FrameDone { seq, draw_ms })) => {
                self.pacer.frame_done(seq, draw_ms);
            }
            Event::Out(Err(RecvError)) | Event::Ctl(Err(RecvError)) => return Ok(false),
            Event::Wake | Event::Timeout => {}
        }
        Ok(true)
    }

    /// Moves new damage into `pending`, keeping only visible terminals.
    fn collect_damage(&mut self) {
        self.damage.take_into(&mut self.pending);
        let visible = &self.visible;
        self.pending.retain(|t| visible.iter().any(|v| v.id == *t));
    }

    /// How long to sleep: `None` without a deadline (nothing to push, the
    /// credit window is full, or the deadline overflowed), `Some(ZERO)` to
    /// push right now.
    fn wait_time(&self, now: Duration) -> Option<Duration> {
        if self.pending.is_empty() {
            return None;
        }
        match self.pacer.ready_at(now) {
            Some(at) if at != Duration::MAX => Some(at.saturating_sub(now)),
            _ => None,
        }
    }

    fn next_event(&self, wait: Option<Duration>) -> Event {
        if let Some(d) = wait {
            select! {
                recv(self.out.rx) -> m => Event::Out(m),
                recv(self.ctl) -> m => Event::Ctl(m),
                recv(self.wake) -> _ => Event::Wake,
                default(d) => Event::Timeout,
            }
        } else {
            select! {
                recv(self.out.rx) -> m => Event::Out(m),
                recv(self.ctl) -> m => Event::Ctl(m),
                recv(self.wake) -> _ => Event::Wake,
            }
        }
    }

    /// Replaces the visible set; newly visible terminals get a full update.
    /// A terminal whose snapshot panicked stays out of it.
    fn show(&mut self, list: Vec<Shown>) {
        let mut old = std::mem::take(&mut self.visible);
        for s in list {
            if self.panicked.contains(&s.id) {
                continue;
            }
            let before = old.iter_mut().find(|v| v.id == s.id);
            if before.is_none() && !self.pending.contains(&s.id) {
                self.pending.push(s.id);
            }
            // A terminal still shown keeps what this session sent of it.
            let (needs_full, primary, seen_releases, sent_starts) = match before {
                Some(v) => (
                    v.needs_full,
                    v.primary,
                    v.seen_releases,
                    std::mem::take(&mut v.sent_starts),
                ),
                None => (true, false, None, Vec::new()),
            };
            self.visible.push(Visible {
                id: s.id,
                state: s.state,
                needs_full,
                primary,
                seen_releases,
                sent_starts,
            });
        }
        let visible = &self.visible;
        self.pending.retain(|t| visible.iter().any(|v| v.id == *t));
    }

    /// Terminal `t` exited and the router dropped its handle: forgets it, so
    /// `panicked` does not grow. It is no longer visible or pending either,
    /// so a report of a panic cannot follow the exit. A query handed over
    /// before the exit, panicked or not, is answered empty: it is never
    /// stepped on the exited terminal's state, so a panic in a step cannot
    /// put `t` back in `panicked` for good (#341).
    fn forget(&mut self, t: TerminalId) {
        self.queries.drop_states_of(t);
        self.panicked.retain(|p| *p != t);
        self.visible.retain(|v| v.id != t);
        self.pending.retain(|p| *p != t);
    }

    /// Pushes every pending terminal as one paced batch sharing `seq`.
    fn push(&mut self, now: Duration) -> io::Result<()> {
        self.push_with(now, &mut snapshot)
    }

    /// [`push`](Self::push) with any snapshot of one terminal, so a panic in
    /// it can be tested.
    fn push_with(&mut self, now: Duration, snap: &mut impl Snapshot) -> io::Result<()> {
        let seq = self.seq + 1;
        let mut sent = false;
        let mut result = Ok(());
        let mut pending = std::mem::take(&mut self.pending);
        let mut retry = Vec::new();
        for id in pending.drain(..) {
            match self.push_terminal(id, seq, snap, &mut sent) {
                Ok(Pushed::Done) => {}
                Ok(Pushed::Retry) => retry.push(id),
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        pending.clear();
        pending.append(&mut retry);
        self.pending = pending;
        if sent {
            self.seq = seq;
            self.pacer.pushed(seq, now);
        }
        result
    }

    /// One terminal's step of a push (batch `seq`): locks it, takes its
    /// snapshot and writes the update; `sent` is set when something was
    /// written. A terminal no longer visible is skipped.
    fn push_terminal(
        &mut self,
        id: TerminalId,
        seq: u64,
        snap: &mut impl Snapshot,
        sent: &mut bool,
    ) -> io::Result<Pushed> {
        let Some(v) = self.visible.iter_mut().find(|v| v.id == id) else {
            return Ok(Pushed::Done);
        };
        // Only a query's wait gives up, and this wait is not one; were it
        // to, the terminal's damage stays pending, never dropped. Were this
        // ever reached it would busy-loop on a zero wait: it is unreachable,
        // as `lock_responsive` returns `Ok(None)` only for queries.
        let Some(guard) = lock_responsive(
            &v.state,
            &mut self.stream,
            &self.out,
            &mut self.deferred,
            &mut self.queries,
            None,
        )?
        else {
            return Ok(Pushed::Retry);
        };
        // Asked under the terminal's lock (see `crate::damage`).
        let primary = self.damage.is_primary(v.id);
        if primary && !v.primary {
            v.needs_full = true;
        }
        v.primary = primary;
        let full = (
            &mut v.needs_full,
            &mut v.seen_releases,
            primary,
            v.sent_starts.as_slice(),
        );
        // Under the terminal's lock, before its state is read.
        let queued = self.latency.on().then(jetty_platform::monotonic_ns);
        let now = Instant::now();
        let id = v.id;
        // Contained so one terminal's bug does not end this window's
        // session. What a panic leaves is safe to touch: the terminal's
        // lock (`SharedTerm`) unlocks on unwind and does
        // not poison, and this session never reads the terminal again;
        // `needs_full` belongs to its entry, which is dropped; and the
        // reused buffers are replaced (`skip_panicked`).
        let snapped = panic::catch_unwind(AssertUnwindSafe(|| {
            snap(guard, id, full, seq, now, &mut self.scratch)
        }));
        let update = match snapped {
            Ok(Some(update)) => update,
            Ok(None) => return Ok(Pushed::Done),
            Err(p) => {
                self.skip_panicked(id, &*p);
                return Ok(Pushed::Done);
            }
        };
        self.write_pushed(id, update, seq, queued, sent)?;
        Ok(Pushed::Done)
    }

    /// Writes terminal `id`'s `update` of batch `seq` (snapshotted at
    /// `queued`, for the latency trace); `sent` is set when something was
    /// written.
    fn write_pushed(
        &mut self,
        id: TerminalId,
        update: TermUpdate,
        seq: u64,
        queued: Option<u64>,
        sent: &mut bool,
    ) -> io::Result<()> {
        let mut out = WriteOutcome::default();
        let rows = write_update(&mut self.stream, update, &mut out, &mut |w, m| {
            write_msg(w, m)
        })?;
        // Keep the row buffer for the next push.
        self.scratch.encoded = rows;
        *sent |= out.written > 0;
        if let Some(v) = self.visible.iter_mut().find(|v| v.id == id) {
            v.written(&mut out, &mut self.scratch.row_starts);
        }
        if let Some(queued) = queued
            && out.written > 0
        {
            trace_answer(&self.latency, id, seq, queued);
        }
        Ok(())
    }

    /// After terminal `t`'s snapshot panicked: forgets the reused buffers
    /// and stops reading `t`.
    fn skip_panicked(&mut self, t: TerminalId, panic: &(dyn Any + Send)) {
        // The panic may have left any reused buffer half-written (rows
        // taken, a builder in the middle of a row): the next snapshot starts
        // from empty ones, as the first push did.
        self.scratch = Scratch::new();
        self.stop_reading(t, "snapshot", panic);
    }

    /// After work on terminal `t` (`what`) panicked: logs it, stops showing
    /// and reading `t` for good, and reports it to the router once, which
    /// stops the terminal.
    fn stop_reading(&mut self, t: TerminalId, what: &'static str, panic: &(dyn Any + Send)) {
        tracing::error!(
            terminal = t.get(),
            what,
            panic = panic_text(panic),
            "work on a terminal panicked; it is no longer read"
        );
        self.visible.retain(|v| v.id != t);
        if self.panicked.contains(&t) {
            return;
        }
        self.panicked.push(t);
        // The inbox is unbounded, so this never blocks; it fails only once
        // the router has ended, when the server is exiting anyway.
        let _ = self.router.send(RouterMsg::TermPanicked(t, what));
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stream.shutdown();
    }
}

/// Logs the key that the update of `t` with `seq`, snapshotted at `queued`
/// and just written, answered, if any: one line per key (see
/// `crate::latency`).
fn trace_answer(latency: &KeyStamps, t: TerminalId, seq: u64, queued: u64) {
    if let Some(key) = latency.answer(t, queued) {
        let pushed = jetty_platform::monotonic_ns();
        tracing::info!(
            target: "jetty_latency",
            t = t.get(),
            seq,
            key,
            queued,
            pushed,
            "key answered"
        );
    }
}

/// What [`write_update`] did.
#[derive(Default)]
struct WriteOutcome {
    /// A row too large to frame was dropped.
    dropped: bool,
    /// Frames written.
    written: u32,
    /// The row starts the update carried (`None` when it carried none),
    /// handed back for reuse.
    row_starts: Option<Vec<Pos>>,
}

/// Writes `update`, splitting it in halves while a frame is too large
/// (`InvalidData`). Every part keeps the same `seq` (duplicate acks are
/// ignored); the parts are partial (`full == false`) and together carry every
/// row. A single row that cannot fit is logged and dropped, and sets
/// `out.dropped`. `out.written` counts frames that reached the wire. Other errors propagate. Returns the row buffer for reuse.
fn write_update<W>(
    w: &mut W,
    update: TermUpdate,
    out: &mut WriteOutcome,
    write: &mut dyn FnMut(&mut W, &ServerMsg) -> io::Result<()>,
) -> io::Result<Vec<EncodedRow>> {
    let msg = ServerMsg::TermUpdate(update);
    let written = write(w, &msg);
    let ServerMsg::TermUpdate(mut u) = msg else {
        return Ok(Vec::new());
    };
    match written {
        Ok(()) => {
            out.written += 1;
            out.row_starts = std::mem::take(&mut u.row_starts);
            Ok(u.changed)
        }
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            if u.changed.len() < 2 {
                tracing::warn!(terminal = u.term.0, error = %e, "update dropped");
                out.dropped = true;
                out.row_starts = std::mem::take(&mut u.row_starts);
                u.changed.clear();
                return Ok(u.changed);
            }
            let tail = u.changed.split_off(u.changed.len() / 2);
            // `TermUpdate` is non-exhaustive: copy the header, then swap rows.
            let head = std::mem::take(&mut u.changed);
            let mut second = u.clone();
            second.changed = tail;
            second.full = false;
            u.changed = head;
            u.full = false;
            let mut head = write_update(w, u, out, write)?;
            let mut tail = write_update(w, second, out, write)?;
            head.append(&mut tail);
            Ok(head)
        }
        Err(e) => Err(e),
    }
}

/// Writes a non-update message. One too large to frame is logged and
/// dropped; other errors end the session. A dropped `SelectedText` is
/// replaced by an empty one: the client queues one copy target per request.
fn write_or_drop(stream: &mut SharedStream, msg: &ServerMsg) -> io::Result<()> {
    write_or_drop_with(msg, &mut |m| write_msg(&mut *stream, m))
}

/// [`write_or_drop`] over any message writer, so the drop path can be tested.
fn write_or_drop_with(
    msg: &ServerMsg,
    write: &mut impl FnMut(&ServerMsg) -> io::Result<()>,
) -> io::Result<()> {
    match write(msg) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            tracing::warn!(error = %e, "message dropped");
            if matches!(msg, ServerMsg::SelectedText { .. }) {
                write(&ServerMsg::SelectedText {
                    text: WireText::default(),
                })?;
            }
            Ok(())
        }
        r => r,
    }
}

/// Writes the coalesced workspace view and Recently closed list, if any.
fn write_latest(stream: &mut SharedStream, latest: &Latest) -> io::Result<()> {
    let mut msgs = Vec::new();
    latest.take_into(&mut msgs);
    for msg in &msgs {
        write_or_drop(stream, msg)?;
    }
    Ok(())
}

/// Writes the last message of a closing client, `last`, after answering
/// every query and `Sync` still waiting in `queries` (a query empty, without
/// a step or a terminal lock), and returns the error that ends the session
/// (and with it the connection): `ConnectionAborted` when every write
/// succeeded, else the first failed write's.
fn closing(
    stream: &mut SharedStream,
    queries: &mut Queries,
    latest: &Latest,
    last: &ServerMsg,
) -> io::Error {
    let written = queries
        .answer_all_empty(stream, latest)
        .and_then(|()| write_or_drop(stream, last));
    match written {
        Err(e) => e,
        Ok(()) => io::Error::new(io::ErrorKind::ConnectionAborted, "window closed"),
    }
}

/// How one terminal's step of a push ended (an error ends the push).
enum Pushed {
    Done,
    /// Its damage stays pending for the next push.
    Retry,
}

/// A change from the router, applied after the current push or query step.
enum Deferred {
    /// The terminals now visible.
    Show(Vec<Shown>),
    /// A terminal that exited.
    Forget(TerminalId),
}

/// Locks `state`, writing queued router messages while waiting: a PTY reader
/// feeding a large batch must not delay workspace views or replies.
/// Visibility changes and terminal exits are queued in `deferred` for after
/// the current push or query step, and queries join `queries` (answering any they supersede).
/// With `for_query`, the wait is for that query's step: `None` once a newer
/// search superseded it.
fn lock_responsive<'a>(
    state: &'a SharedTerm,
    stream: &mut SharedStream,
    out: &Inbox,
    deferred: &mut Vec<Deferred>,
    queries: &mut Queries,
    for_query: Option<u64>,
) -> io::Result<Option<TermGuard<'a>>> {
    loop {
        if let Some(guard) = state.try_lock_for(LOCK_SLICE) {
            return Ok(Some(guard));
        }
        while let Ok(m) = out.rx.try_recv() {
            match m {
                Outgoing::Msg(m) => {
                    out.latest.uncount(&m);
                    write_or_drop(stream, &m)?;
                }
                Outgoing::Latest => write_latest(stream, &out.latest)?,
                Outgoing::Show(list) => {
                    out.latest.uncount_show(list.len());
                    deferred.push(Deferred::Show(list));
                }
                Outgoing::Forget(t) => deferred.push(Deferred::Forget(t)),
                Outgoing::Close(m) => return Err(closing(stream, queries, &out.latest, &m)),
                Outgoing::Query(q) => queries.arrive(q, stream, &out.latest)?,
                Outgoing::Sync(id) => queries.sync(id, stream, &out.latest)?,
            }
        }
        if for_query.is_some_and(|id| queries.next_id() != Some(id)) {
            return Ok(None);
        }
    }
}

/// One terminal's snapshot, as [`snapshot`] takes it.
trait Snapshot:
    FnMut(
    TermGuard<'_>,
    TerminalId,
    (&mut bool, &mut Option<u64>, bool, &[Pos]),
    u64,
    Instant,
    &mut Scratch,
) -> Option<TermUpdate>
{
}

impl<F> Snapshot for F where
    F: FnMut(
        TermGuard<'_>,
        TerminalId,
        (&mut bool, &mut Option<u64>, bool, &[Pos]),
        u64,
        Instant,
        &mut Scratch,
    ) -> Option<TermUpdate>
{
}

/// Takes the terminal's damage and copies the changed rows under its lock
/// (`st`), then encodes them outside it. `None` if nothing changed. A
/// session that is not the terminal's damage consumer (`primary`, see
/// `crate::damage`) copies every row and leaves the damage alone.
/// `seen_releases` is the session's last value of `sync_releases` (`None`
/// before its first snapshot: no released frame is owed); `now` is
/// the time a synchronized update's deadline is measured against; while one
/// holds the terminal nothing is sent, not even a full update the session
/// owes (`needs_full` stays set). The update carries the row starts when it
/// is full or they differ from `sent_starts`, the last this session wrote for
/// the terminal; otherwise `None`.
fn snapshot(
    mut st: TermGuard<'_>,
    id: TerminalId,
    (needs_full, seen_releases, primary, sent_starts): (&mut bool, &mut Option<u64>, bool, &[Pos]),
    seq: u64,
    now: Instant,
    s: &mut Scratch,
) -> Option<TermUpdate> {
    let (cols, rows) = st.size();
    let kind = if primary {
        st.take_damage(now, &mut s.rows)
    } else if st.sync_deadline().is_some_and(|deadline| deadline > now)
        && seen_releases.is_none_or(|seen| seen == st.sync_releases())
    {
        // Mid synchronized update: keep the previous frame, as
        // `take_damage` does; its end marks the terminal again. An
        // overdue deadline is no longer a hold, and an update released
        // since this session's last snapshot owes it a frame even if
        // another has begun (a session with no snapshot yet is owed none).
        DamageKind::None
    } else {
        // Another session may take the damage: every row, damage untouched.
        s.rows.clear();
        s.rows.extend(0..rows);
        DamageKind::Full
    };
    // After `take_damage`, which may release an overdue update itself.
    *seen_releases = Some(st.sync_releases());
    // Still mid synchronized update with no frame owed: a full update this
    // session owes waits too (`needs_full` stays), or it would show the
    // half-drawn frame. The update's end, or the reader's flush at its
    // deadline, marks the terminal again.
    if kind == DamageKind::None && st.sync_deadline().is_some_and(|deadline| deadline > now) {
        return None;
    }
    if *needs_full {
        s.rows.clear();
        s.rows.extend(0..rows);
    } else if kind == DamageKind::None {
        return None;
    }
    let full = *needs_full || kind == DamageKind::Full;
    st.snapshot_rows(&s.rows, &mut s.raw);
    let cursor = st.cursor();
    let modes = st.modes();
    let viewport_offset = st.viewport_offset();
    let history = st.history();
    st.row_starts(&mut s.row_starts);
    let oldest = st.oldest();
    drop(st);
    *needs_full = false;
    // Compared outside the lock. Left in the scratch when unchanged.
    let row_starts =
        (full || s.row_starts != sent_starts).then(|| std::mem::take(&mut s.row_starts));
    // The rows of the update last written are encoded over, their storage reused.
    encode_rows(&s.raw, &mut s.builder, &mut s.encoded);
    Some(TermUpdate {
        term: id.into(),
        seq,
        cols,
        rows,
        changed: std::mem::take(&mut s.encoded),
        full,
        cursor,
        modes,
        viewport_offset,
        history,
        row_starts,
        oldest,
    })
}

#[cfg(test)]
mod tests;
