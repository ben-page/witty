//! A client's session thread: owns its [`PushPacer`] and every write to its
//! socket.
//!
//! It sleeps until one of: a router message, pacing feedback from the reader,
//! a damage wake-up, or the pacer's deadline. When the pacer allows a push it
//! snapshots each dirty visible terminal under that terminal's lock, encodes
//! the rows outside the lock and writes one `TermUpdate` per terminal. All
//! updates of one push share a `seq`; the pacer counts the push once (see `push`).
//!
//! With the latency trace on, the push also logs which update answered a
//! key (see `crate::latency`).
//!
//! It also runs the window's ops, the scrolls and resizes of its terminals, in
//! the order the router handed them over and before the pushes and the queries
//! that come after them (see `ops`), and answers the window's queries of its
//! terminals' text, in that order too, a step at a time between looks at its
//! other inputs (see `queries`). It writes each `Synced` once the queries and
//! ops handed over before its `Sync` are done (see `line`). An upgrade holds
//! the ops until it ends (see `ops`).
//!
//! The server closes a window with a last message (`Outgoing::Close`): the
//! session drops the ops still waiting and answers every query and `Sync`
//! still waiting, in order (a query empty), before that message. So a scroll
//! or resize that still waits then is lost: a terminal that lives on detached
//! keeps its old size and place until a window shows it again, which sends
//! its own size. A window that detaches, or whose connection is cut, gets no
//! last message: the router shuts its socket and lets go of its queue. The
//! session goes on until a write fails, or until it next looks at its queue
//! once the window's reader has ended too; then what is left goes with it,
//! unlogged. Until then each op in its line runs once it has its terminal's
//! lock (`lock_responsive` does not see the end), so a scroll or resize may
//! still apply after the detach; one still in the queue may run or be lost.
//!
//! A panic in one terminal's snapshot or encode is contained (standards §2):
//! the push skips that terminal and sends the others, the session never
//! reads it again, and the router is told once, so it stops the terminal. A
//! panic in an op or a query step is contained the same way.
//!
//! A stuck client stalls only this thread: the router and the PTY readers
//! never wait for it. Nor does the router ever wait for a terminal's lock:
//! what a window asks that needs one waits for it here. Meanwhile a terminal
//! whose PTY reader holds its lock for a long batch does not hold up this
//! client's other messages: the lock is awaited in short slices, writing
//! queued router messages in between.

use std::any::Any;
use std::io;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvError, Sender, select};
use witty_core::{PushPacer, TerminalId, WindowId};
use witty_protocol::{Pos, ServerMsg, WireText, write_msg};
use witty_term::TermState;
use witty_term::ports::{SharedTerm, TermGuard};

use crate::client::{Control, Inbox, Latest, Outgoing, SharedStream, Shown};
use crate::damage::ClientDamage;
use crate::latency::KeyStamps;
use crate::query::{Answer, Query};
use crate::router::{RouterMsg, panic_text};
use line::Line;
use ops::Pass;
use push::Scratch;

mod line;
mod ops;
mod push;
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
    /// Placements last written. The session never holds on to source bytes after a push.
    sent_images: Option<push::SentImages>,
    /// Last palette written, kept until this view disappears.
    sent_colors: Option<Box<witty_protocol::ScreenColors>>,
    /// The failed commands' rows last written, kept as `sent_starts` is.
    sent_failed: Vec<u16>,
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
    /// Visibility changes and exits received in the middle of a push, an op
    /// or a query step, applied after it.
    deferred: Vec<Deferred>,
    scratch: Scratch,
    /// The latency trace's key stamps, shared with the router.
    latency: Arc<KeyStamps>,
    /// The router's inbox, for reporting a terminal whose snapshot, op or
    /// query step panicked.
    router: Sender<RouterMsg>,
    /// Terminals whose snapshot, op or query step panicked: never shown or read
    /// again (the router stops them). Pruned when the router reports the
    /// terminal's exit (`forget`).
    panicked: Vec<TerminalId>,
    /// The window's queries and ops not yet done, and the `Sync`s behind them.
    line: Line,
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
            line: Line::new(),
        }
    }

    /// Runs until the reader or the router lets go of this client, or a write
    /// fails. Dropping the session (also on panic) shuts the socket down, so
    /// the reader ends and the router forgets the client.
    pub(crate) fn run(mut self) {
        let _span = tracing::info_span!("client", window = self.window.get()).entered();
        loop {
            match self.round() {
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

    /// One round: a pass of the ops, then a push if one is due, else the next
    /// event, or what is ready now while a query or an op can be worked on.
    /// `Ok(false)` once the reader or the router has let go of this client.
    ///
    /// It sleeps for the next event when nothing can be done before one: with
    /// nothing in the line, or with the first op held and no query ahead of it.
    /// The end of the hold is not missed: the router sends a message after it,
    /// and nothing is taken from the queue between the pass's look at the hold
    /// and the sleep.
    fn round(&mut self) -> io::Result<bool> {
        let pass = self.run_ops()?;
        self.apply_deferred();
        self.collect_damage();
        let now = self.epoch.elapsed();
        let wait = self.wait_time(now);
        if wait == Some(Duration::ZERO) {
            self.push(now).map(|()| true)
        } else if self.line.is_empty() || (pass == Pass::Held && self.line.next_query().is_none()) {
            let event = self.next_event(wait);
            self.handle(event)
        } else {
            self.turn_with(&mut Query::step)
        }
    }

    /// One turn while queries or ops can be worked on, without sleeping:
    /// handles every event ready now (in arrival order, what the router hands
    /// over joining the line in order), then runs a pass of the ops and takes
    /// one query step. The drain handles at most as many events as were queued
    /// at the look, so a window flooding messages cannot starve its own query:
    /// what arrives meanwhile waits for the next turn. It looks at least once
    /// even with nothing queued: a disconnected channel counts no events but is
    /// ready, so a reader or router that let go is seen while queries or ops
    /// run. `Ok(false)` once the reader or the router has let go of this
    /// client.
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
        // The drain may have taken in ops, which run before a later query.
        self.run_ops()?;
        self.apply_deferred();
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
                    &mut self.line,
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
                self.line.add_query(q, &mut self.stream, &self.out.latest)?;
            }
            Event::Out(Ok(Outgoing::Op(op))) => self.line.add_op(op),
            Event::Out(Ok(Outgoing::Sync(id))) => {
                self.line.add_sync(id, &mut self.stream, &self.out.latest)?;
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

    /// Applies the changes that came in the middle of other work. After every
    /// pass of the ops, whose lock waits may have added some, and so also
    /// after the push or query step before it: none is left when the session
    /// sleeps or handles the next change.
    fn apply_deferred(&mut self) {
        for change in std::mem::take(&mut self.deferred) {
            match change {
                Deferred::Show(list) => self.show(list),
                Deferred::Forget(t) => self.forget(t),
            }
        }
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
            let (
                needs_full,
                primary,
                seen_releases,
                sent_starts,
                sent_images,
                sent_colors,
                sent_failed,
            ) = match before {
                Some(v) => (
                    v.needs_full,
                    v.primary,
                    v.seen_releases,
                    std::mem::take(&mut v.sent_starts),
                    v.sent_images.take(),
                    v.sent_colors.take(),
                    std::mem::take(&mut v.sent_failed),
                ),
                None => (true, false, None, Vec::new(), None, None, Vec::new()),
            };
            self.visible.push(Visible {
                id: s.id,
                state: s.state,
                needs_full,
                primary,
                seen_releases,
                sent_starts,
                sent_images,
                sent_colors,
                sent_failed,
            });
        }
        let visible = &self.visible;
        self.pending.retain(|t| visible.iter().any(|v| v.id == *t));
    }

    /// Terminal `t` exited and the router dropped its handle: forgets it, so
    /// `panicked` does not grow. It is no longer visible or pending either,
    /// so a report of a panic cannot follow the exit. A query handed over
    /// before the exit, panicked or not, is answered empty, and an op skipped:
    /// neither is run on the exited terminal's state, so a panic in one cannot
    /// put `t` back in `panicked` for good (#341).
    fn forget(&mut self, t: TerminalId) {
        self.line.forget(t);
        self.panicked.retain(|p| *p != t);
        self.visible.retain(|v| v.id != t);
        self.pending.retain(|p| *p != t);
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

/// Writes the last message of a closing client, `last`, after emptying `line`:
/// its ops are dropped, and every query and `Sync` still waiting is answered
/// (a query empty, without a step or a terminal lock). Returns the error that
/// ends the session (and with it the connection): `ConnectionAborted` when
/// every write succeeded, else the first failed write's.
fn closing(
    stream: &mut SharedStream,
    line: &mut Line,
    latest: &Latest,
    last: &ServerMsg,
) -> io::Error {
    let written = line
        .close(stream, latest)
        .and_then(|()| write_or_drop(stream, last));
    match written {
        Err(e) => e,
        Ok(()) => io::Error::new(io::ErrorKind::ConnectionAborted, "window closed"),
    }
}

/// A change from the router, applied after the current push, op or query step.
enum Deferred {
    /// The terminals now visible.
    Show(Vec<Shown>),
    /// A terminal that exited.
    Forget(TerminalId),
}

/// Locks `state`, writing queued router messages while waiting: a PTY reader
/// feeding a large batch must not delay workspace views or replies.
/// Visibility changes and terminal exits are queued in `deferred` for after
/// the current push, op or query step, and queries (answering any they
/// supersede), ops and `Sync`s join `line`. The line hears of an exit at once
/// too: the op or query this wait is for may be the exited terminal's, and
/// neither runs on it.
/// With `for_query`, the wait is for that query's step: `None` once a newer
/// span or search superseded it.
fn lock_responsive<'a>(
    state: &'a SharedTerm,
    stream: &mut SharedStream,
    out: &Inbox,
    deferred: &mut Vec<Deferred>,
    line: &mut Line,
    for_query: Option<u64>,
) -> io::Result<Option<TermGuard<'a>>> {
    loop {
        if let Some(guard) = state.try_lock_for(LOCK_SLICE) {
            return Ok(Some(guard));
        }
        // At most what is queued now: messages that come as fast as they are
        // written would otherwise keep this session from a lock that is free.
        for m in out.rx.try_iter().take(out.rx.len()) {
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
                Outgoing::Forget(t) => {
                    line.forget(t);
                    deferred.push(Deferred::Forget(t));
                }
                Outgoing::Close(m) => return Err(closing(stream, line, &out.latest, &m)),
                Outgoing::Query(q) => line.add_query(q, stream, &out.latest)?,
                Outgoing::Op(op) => line.add_op(op),
                Outgoing::Sync(id) => line.add_sync(id, stream, &out.latest)?,
            }
        }
        if for_query.is_some_and(|id| line.first_query() != Some(id)) {
            return Ok(None);
        }
    }
}

#[cfg(test)]
mod test_support;
#[cfg(test)]
mod tests;
