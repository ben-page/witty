//! Per-client wiring: the shared socket, the reader thread, and the channels
//! between the reader, the router and the session thread.
//!
//! Message paths:
//! - reader → session (`Control`, bounded): `Pace` and `FrameDone` go straight
//!   to the pacer without a router hop. The channel is bounded so a client
//!   that floods acks while not reading its socket only blocks its own reader.
//! - reader → router (`RouterMsg`, unbounded): every other command.
//! - router → session ([`Outbox`]): views, replies, visibility, queries, ops
//!   (scrolls and resizes) and `Sync`s.
//!   The router never blocks on a slow client. Workspace views, the workspace list, the
//!   Recently closed list, the Overview and busy flags are coalesced: a newer one replaces one
//!   not yet written, so a client that reads slowly (or not at all) gets the latest of each.
//!   Program notifications wait beside them and are written just before the
//!   Overview, so no Overview queued after a notification overtakes it.
//!   Every other message is counted, and so are a query, an op, a `Sync` and a
//!   `Show`, each from its hand-over until the session takes it from its queue
//!   (a query until its answer is written, an op until it is done, a `Sync`
//!   until its `Synced` is written). Each weighs what it holds: a message its
//!   encoded size, a query its own size and text, a `Show` its list, each plus
//!   a queue slot; an op the slot alone, which holds all of it. A `Forget`
//!   (one per terminal exit), a `Close` (the last message) and a `Latest` (at
//!   most one queued, its contents counted or coalesced) are not counted. A
//!   client whose backlog is over [`MAX_QUEUED_BYTES`] or [`MAX_QUEUED_MSGS`] is
//!   refused and dropped by the router, so a client that stops reading cannot
//!   grow the server without bound.
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use jetty_core::{TerminalId, WindowId};
use jetty_platform::{Stream, set_read_timeout, shutdown_stream, shutdown_stream_write};
use jetty_protocol::{
    AttachTo, ClientMsg, FrameReader, LaunchSpec, MAX_CLOSED_SESSIONS, MAX_WORKSPACES,
    NotificationView, OverviewView, ServerMsg, SessionView, WireVec, WorkspaceSummary,
    WorkspaceView, cap_refusal, encoded_len, validate_client_msg,
};
use jetty_term::ports::SharedTerm;
use parking_lot::Mutex;

use crate::damage::ClientDamage;
use crate::latency::KeyStamps;
use crate::query::Query;
use crate::router::RouterMsg;
use crate::session::Session;
use crate::term_op::TermOp;

/// Most `Pace`/`FrameDone` messages queued between reader and session.
const CONTROL_QUEUE: usize = 256;

/// Most bytes (as [`queued_size`] weighs them) of counted messages queued for
/// one client before it is dropped.
pub(crate) const MAX_QUEUED_BYTES: usize = 64 * 1024 * 1024;

/// Most counted messages queued for one client before it is dropped.
pub(crate) const MAX_QUEUED_MSGS: usize = 4096;

/// How much a client may have queued before it is dropped. The default is
/// the production budget (`MAX_QUEUED_BYTES`, `MAX_QUEUED_MSGS`); tests
/// start a server with a small one so crossing it is cheap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueBudget {
    /// Most bytes of counted messages queued for one client.
    pub bytes: usize,
    /// Most counted messages queued for one client.
    pub msgs: usize,
}

impl Default for QueueBudget {
    fn default() -> Self {
        Self {
            bytes: MAX_QUEUED_BYTES,
            msgs: MAX_QUEUED_MSGS,
        }
    }
}

/// What every counted message, query, op or `Show` weighs against the bytes
/// budget on top of what it holds: the queue slot it takes.
const QUEUED_OVERHEAD: usize = size_of::<Outgoing>();

/// What a queued message weighs against the budgets: the bytes the session
/// will write for it plus its queue slot. Every variant is weighed the same
/// way, so a new one needs no new arm. An unencodable message weighs the slot
/// alone: the session's write refuses it.
pub(crate) fn queued_size(msg: &ServerMsg) -> usize {
    QUEUED_OVERHEAD + encoded_len(msg).unwrap_or(0)
}

/// What a `Show` of `len` terminals weighs against the budgets until the
/// session takes it: its list plus its queue slot.
fn show_size(len: usize) -> usize {
    QUEUED_OVERHEAD + len * size_of::<Shown>()
}

/// A connected socket shared by a client's reader and session threads
/// (`&Stream` is both `Read` and `Write`).
#[derive(Clone)]
pub(crate) struct SharedStream {
    stream: Arc<Stream>,
    /// While set, every read waits at most until this instant (the handshake
    /// deadline, shared by all clones), however slowly the peer sends.
    deadline: Arc<Mutex<Option<Instant>>>,
}

impl SharedStream {
    pub(crate) fn new(s: Stream) -> Self {
        Self {
            stream: Arc::new(s),
            deadline: Arc::new(Mutex::new(None)),
        }
    }

    pub(crate) fn get(&self) -> &Stream {
        &self.stream
    }

    /// Bounds every later read to end by `at`; `None` lifts the bound (the
    /// caller also clears the socket's read timeout).
    pub(crate) fn set_deadline(&self, at: Option<Instant>) {
        *self.deadline.lock() = at;
    }

    /// Ends the connection in both directions, waking a blocked reader or
    /// writer. Errors mean the peer is already gone.
    pub(crate) fn shutdown(&self) {
        let _ = shutdown_stream(&self.stream);
    }

    /// Ends the writing half: the peer reads what was written, then the end
    /// of the stream, while this side can still read what the peer sends.
    ///
    /// # Errors
    /// The `shutdown` call failed (for example, the peer is already gone).
    pub(crate) fn shutdown_write(&self) -> io::Result<()> {
        shutdown_stream_write(&self.stream)
    }
}

impl Read for SharedStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let deadline = *self.deadline.lock();
        if let Some(at) = deadline {
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            set_read_timeout(&self.stream, Some(left))?;
        }
        (&*self.stream).read(buf)
    }
}

impl Write for SharedStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.stream).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.stream).flush()
    }
}

/// The router's hold on a client's connection: all it can do with it is cut
/// it. It names no socket: production's cuts the client's socket (see
/// [`Hangup::socket`]); a test's does what the test needs.
#[derive(Clone)]
pub(crate) struct Hangup(Arc<dyn Fn() + Send + Sync>);

impl Hangup {
    /// Shuts `stream` down in both directions when cut, waking its
    /// session's blocked write and its reader.
    pub(crate) fn socket(stream: SharedStream) -> Self {
        Self(Arc::new(move || stream.shutdown()))
    }

    /// Runs `cut` when cut: a test's connection.
    #[cfg(test)]
    pub(crate) fn new(cut: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(cut))
    }

    /// Ends the connection.
    pub(crate) fn shutdown(&self) {
        (self.0)();
    }
}

/// A terminal the client now shows, with the state its session reads.
pub(crate) struct Shown {
    pub(crate) id: TerminalId,
    pub(crate) state: SharedTerm,
}

/// What a query weighs against the budgets until it is answered: its boxed
/// self, the text it holds and its queue slot.
fn query_size(q: &Query) -> usize {
    QUEUED_OVERHEAD + size_of::<Query>() + q.held()
}

/// What an op weighs against the budgets until it is done: its queue slot, which holds the whole [`TermOp`].
const OP_SIZE: usize = QUEUED_OVERHEAD;

/// What the router sends a session thread.
pub(crate) enum Outgoing {
    /// Write this message now (not paced).
    Msg(ServerMsg),
    /// The terminals now visible; newly visible ones get a full update.
    /// Counted against the budgets until the session takes it.
    Show(Vec<Shown>),
    /// Write this last message, then end the session (which closes the
    /// connection). Queued behind every message already sent.
    Close(ServerMsg),
    /// Write whatever [`Latest`] holds now (the newest workspace view,
    /// workspace list, Recently closed list, waiting notifications and
    /// Overview). At most one is queued at a time.
    Latest,
    /// Answer this query in its turn (see `crate::session`). Boxed: a query
    /// is larger than the other variants.
    Query(Box<Query>),
    /// Scroll or resize a terminal in its turn (see `crate::session`).
    Op(TermOp),
    /// Write `Synced { id }` once every query handed over before it is
    /// answered and every op done (see `crate::session`).
    Sync(u64),
    /// This terminal exited and the router dropped its handle: forget it
    /// (see `crate::session`). Not counted against the budgets.
    Forget(TerminalId),
}

/// The newest workspace view, workspace list, Recently closed list, Overview
/// and busy flags not yet written, and the size of the counted messages queued.
pub(crate) struct Latest {
    budget: QueueBudget,
    slot: Mutex<LatestSlot>,
    queued_bytes: AtomicUsize,
    queued_msgs: AtomicUsize,
}

#[derive(Default)]
struct LatestSlot {
    workspace: Option<WorkspaceView>,
    /// The list of every workspace.
    workspaces: Option<WireVec<WorkspaceSummary, MAX_WORKSPACES>>,
    closed: Option<WireVec<SessionView, MAX_CLOSED_SESSIONS>>,
    /// Program notifications not yet written, in order (not coalesced).
    notifications: Vec<NotificationView>,
    overview: Option<OverviewView>,
    /// The newest flag per terminal.
    busy: BTreeMap<TerminalId, bool>,
    /// An [`Outgoing::Latest`] is queued and not yet taken.
    queued: bool,
}

impl Latest {
    fn new(budget: QueueBudget) -> Self {
        Self {
            budget,
            slot: Mutex::default(),
            queued_bytes: AtomicUsize::new(0),
            queued_msgs: AtomicUsize::new(0),
        }
    }

    /// Appends what is waiting to `out`: the workspace view, then the
    /// workspace list, then the Recently closed list, then the notifications,
    /// then the Overview, then the busy flags. The next message put queues a
    /// fresh [`Outgoing::Latest`].
    pub(crate) fn take_into(&self, out: &mut Vec<ServerMsg>) {
        let mut slot = self.slot.lock();
        slot.queued = false;
        out.extend(slot.workspace.take().map(ServerMsg::Workspace));
        out.extend(slot.workspaces.take().map(ServerMsg::Workspaces));
        out.extend(slot.closed.take().map(ServerMsg::ClosedSessions));
        for n in slot.notifications.drain(..) {
            let m = ServerMsg::TerminalNotification(n);
            self.uncount(&m);
            out.push(m);
        }
        out.extend(slot.overview.take().map(ServerMsg::Overview));
        out.extend(
            std::mem::take(&mut slot.busy)
                .into_iter()
                .map(|(term, busy)| ServerMsg::ForegroundBusy {
                    term: term.into(),
                    busy,
                }),
        );
    }

    /// Stops counting `msg`, which the session has taken from its queue.
    pub(crate) fn uncount(&self, msg: &ServerMsg) {
        self.discount(queued_size(msg));
    }

    /// Stops counting query `q`, whose answer the session has written.
    pub(crate) fn uncount_query(&self, q: &Query) {
        self.discount(query_size(q));
    }

    /// Stops counting an op, which the session is done with.
    pub(crate) fn uncount_op(&self) {
        self.discount(OP_SIZE);
    }

    /// Stops counting a `Show` of `len` terminals, which the session has taken
    /// from its queue.
    pub(crate) fn uncount_show(&self, len: usize) {
        self.discount(show_size(len));
    }

    /// Holds the slot until the returned guard drops: a router that queues a
    /// view, list, Overview or message meanwhile waits for it.
    #[cfg(test)]
    pub(crate) fn hold(&self) -> impl Sized + '_ {
        self.slot.lock()
    }

    /// How many counted messages, queries, ops, `Sync`s and `Show`s are queued.
    #[cfg(test)]
    pub(crate) fn queued_msgs(&self) -> usize {
        self.queued_msgs.load(Ordering::Relaxed)
    }

    /// What the counted items queued weigh, in bytes.
    #[cfg(test)]
    pub(crate) fn queued_bytes(&self) -> usize {
        self.queued_bytes.load(Ordering::Relaxed)
    }

    /// Forgets busy flags of terminals not in `keep`.
    fn retain_busy(&self, keep: &[TerminalId]) {
        self.slot.lock().busy.retain(|t, _| keep.contains(t));
    }

    /// Counts one more queued item of `bytes()` bytes, unless the backlog is already over a budget: then counts
    /// nothing (and does not weigh the item) and returns `false`, and the caller drops it. Every count is undone
    /// by [`discount`](Self::discount), with the same size function, once the item leaves the queue.
    fn count(&self, bytes: impl FnOnce() -> usize) -> bool {
        if self.over_budget() {
            return false;
        }
        self.queued_bytes.fetch_add(bytes(), Ordering::Relaxed);
        self.queued_msgs.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// Undoes one [`count`](Self::count) of `bytes` bytes.
    fn discount(&self, bytes: usize) {
        self.queued_bytes.fetch_sub(bytes, Ordering::Relaxed);
        self.queued_msgs.fetch_sub(1, Ordering::Relaxed);
    }

    fn over_budget(&self) -> bool {
        self.queued_bytes.load(Ordering::Relaxed) > self.budget.bytes
            || self.queued_msgs.load(Ordering::Relaxed) > self.budget.msgs
    }
}

/// The router's (and the reader's) sending side of a client's session.
#[derive(Clone)]
pub(crate) struct Outbox {
    tx: Sender<Outgoing>,
    latest: Arc<Latest>,
}

/// The session's receiving side of an [`Outbox`].
pub(crate) struct Inbox {
    /// Messages in the order queued.
    pub(crate) rx: Receiver<Outgoing>,
    /// What an [`Outgoing::Latest`] stands for.
    pub(crate) latest: Arc<Latest>,
}

/// A new outbox, limited to `budget`, and the session's end of it.
pub(crate) fn outbox(budget: QueueBudget) -> (Outbox, Inbox) {
    let (tx, rx) = unbounded();
    let latest = Arc::new(Latest::new(budget));
    let out = Outbox {
        tx,
        latest: Arc::clone(&latest),
    };
    (out, Inbox { rx, latest })
}

impl Outbox {
    /// Queues `msg`, written in order and unpaced. A workspace view, a
    /// Recently closed list, an Overview or a busy flag replaces one still
    /// waiting (the same terminal's, for a flag) and is written where the first of them
    /// was queued. A program notification waits with them, counted, and is
    /// written before the Overview: an Overview queued after it (one that
    /// shows the status it caused) can join a `Latest` queued before it, but
    /// is never written first (the tray helper relies on it). Returns false
    /// once the session has ended, or once the client's backlog is already
    /// over a budget: the caller drops it.
    pub(crate) fn msg(&self, msg: ServerMsg) -> bool {
        let mut slot = self.latest.slot.lock();
        match msg {
            ServerMsg::Workspace(v) => slot.workspace = Some(v),
            ServerMsg::ClosedSessions(list) => slot.closed = Some(list),
            ServerMsg::Overview(v) => slot.overview = Some(v),
            ServerMsg::TerminalNotification(n) => {
                let size = || queued_size(&ServerMsg::TerminalNotification(n.clone()));
                if !self.latest.count(size) {
                    return false;
                }
                slot.notifications.push(n);
            }
            ServerMsg::ForegroundBusy { term, busy } => {
                slot.busy.insert(term.into(), busy);
            }
            // The barrier has one way in: it must not pass through the ordinary arm below.
            ServerMsg::Synced { id } => {
                drop(slot);
                return self.sync(id);
            }
            // The rest are queued in order, counted against the budgets.
            other @ (ServerMsg::Welcome { .. }
            | ServerMsg::Incompatible { .. }
            | ServerMsg::TermUpdate(_)
            | ServerMsg::SelectedText { .. }
            | ServerMsg::Notice { .. }
            | ServerMsg::WindowClosed
            | ServerMsg::OpenWindow { .. }
            | ServerMsg::TabDropOffered { .. }
            | ServerMsg::Workspaces(_)
            | ServerMsg::RepoOffer { .. }
            | ServerMsg::Activity { .. }
            | ServerMsg::ActivityOutput { .. }
            | ServerMsg::ConsentRequest(_)
            | ServerMsg::Raise { .. }
            | ServerMsg::OpenOverview { .. }
            | ServerMsg::OverviewRequest(_)
            | ServerMsg::Span { .. }
            | ServerMsg::SearchResult { .. }
            | ServerMsg::NeedsYou { .. }
            | ServerMsg::JettyMode { .. }
            | ServerMsg::SearchMatches { .. }
            | ServerMsg::HandedOff
            | ServerMsg::Link { .. }
            | ServerMsg::Upgrading
            | ServerMsg::Relaunch { .. }
            | ServerMsg::UpgradeAborted { .. }
            | ServerMsg::Exiting
            | ServerMsg::CloseAsks { .. }
            | ServerMsg::Placed { .. }) => {
                drop(slot);
                return self.latest.count(|| queued_size(&other))
                    && self.tx.send(Outgoing::Msg(other)).is_ok();
            }
        }
        if slot.queued {
            return true;
        }
        slot.queued = true;
        self.tx.send(Outgoing::Latest).is_ok()
    }

    /// Hands query `q` to the session, which answers it in its turn. It is
    /// counted like a message until its answer is written. Returns false once
    /// the session has ended, or once the client's backlog is already over a
    /// budget: the caller drops it.
    pub(crate) fn query(&self, q: Query) -> bool {
        self.latest.count(|| query_size(&q)) && self.tx.send(Outgoing::Query(Box::new(q))).is_ok()
    }

    /// Hands `op` to the session, which runs it in its turn. It is counted
    /// like a message until it is done. Returns false once the session has
    /// ended, or once the client's backlog is already over a budget: the
    /// caller drops it.
    pub(crate) fn op(&self, op: TermOp) -> bool {
        self.latest.count(|| OP_SIZE) && self.tx.send(Outgoing::Op(op)).is_ok()
    }

    /// Hands a `Sync { id }` to the session, which writes `Synced { id }` once
    /// every query handed over before it is answered and every op done: after
    /// everything queued before it, unlike a message, which overtakes a
    /// running query and an op that waits for its terminal. Counted
    /// like a query until the `Synced` is written. Returns false once the
    /// session has ended, or once the client's backlog is already over a
    /// budget: the caller drops it.
    pub(crate) fn sync(&self, id: u64) -> bool {
        self.latest.count(|| queued_size(&ServerMsg::Synced { id }))
            && self.tx.send(Outgoing::Sync(id)).is_ok()
    }

    /// Queues the list of every workspace, coalesced like a workspace view:
    /// it replaces a list still waiting and is written where the first was
    /// queued. A session that has ended is noticed by its reader.
    pub(crate) fn workspaces(&self, list: WireVec<WorkspaceSummary, MAX_WORKSPACES>) {
        let mut slot = self.latest.slot.lock();
        slot.workspaces = Some(list);
        if !slot.queued {
            slot.queued = true;
            let _ = self.tx.send(Outgoing::Latest);
        }
    }

    /// Queues an Overview, coalesced: it replaces one still waiting and is
    /// written where the first was queued. False once the session has ended.
    pub(crate) fn overview(&self, v: OverviewView) -> bool {
        self.msg(ServerMsg::Overview(v))
    }

    /// Drops waiting busy flags of terminals not in `keep` (they left the
    /// client's workspace), so the slot cannot outgrow it.
    pub(crate) fn retain_busy(&self, keep: &[TerminalId]) {
        self.latest.retain_busy(keep);
    }

    /// Replaces the visible set (see [`Outgoing::Show`]). Counted like a
    /// message until the session takes it. Returns false once the session has
    /// ended, or once the client's backlog is already over a budget: the
    /// caller drops it.
    pub(crate) fn show(&self, list: Vec<Shown>) -> bool {
        self.latest.count(|| show_size(list.len())) && self.tx.send(Outgoing::Show(list)).is_ok()
    }

    /// Tells the session terminal `t` exited (see [`Outgoing::Forget`]). Costs
    /// nothing against the budgets (one per exit, a few bytes); a session that
    /// has ended needs no telling.
    pub(crate) fn forget(&self, t: TerminalId) {
        let _ = self.tx.send(Outgoing::Forget(t));
    }

    /// Queues the last message (see [`Outgoing::Close`]).
    pub(crate) fn close(&self, msg: ServerMsg) {
        let _ = self.tx.send(Outgoing::Close(msg));
    }
}

/// Pacing feedback from the reader to the session.
pub(crate) enum Control {
    Pace(f32),
    FrameDone { seq: u64, draw_ms: f32 },
}

/// The router's handle on a client.
pub(crate) struct ClientLink {
    pub(crate) window: WindowId,
    pub(crate) out: Outbox,
    pub(crate) damage: Arc<ClientDamage>,
    /// Cuts the connection.
    pub(crate) hangup: Hangup,
    /// The workspace the client asked to show.
    pub(crate) attach: AttachTo,
    /// What the first tab runs when the attach creates a workspace. Boxed:
    /// it would otherwise make every [`RouterMsg`] larger.
    pub(crate) launch: Option<Box<LaunchSpec>>,
    /// The client's `DBUS_SESSION_BUS_ADDRESS`, if it sent one: where the tray helper connects.
    pub(crate) session_bus: Option<String>,
    /// Asked to show the Overview once it attaches as an Overview window, wherever that attach runs: a plain attach
    /// whose wait for the relaunched windows ended without them (`router::reattach`).
    pub(crate) show_overview: bool,
    /// A launch's handoff that no window took ([`attach_instead`](Self::attach_instead)): its window starts as having
    /// said single window mode, which the launch read from the settings, whenever the attach runs (`router::attach`).
    pub(crate) handoff: bool,
    /// The session thread, so the router can wait for a closing client's last
    /// message to be written before the server exits.
    pub(crate) session: thread::JoinHandle<()>,
}

impl ClientLink {
    /// Attaches as `to` in place of what the client asked; a launch's handoff is remembered as one.
    pub(crate) fn attach_instead(&mut self, to: AttachTo) {
        self.handoff |= matches!(self.attach, AttachTo::Handoff { .. });
        self.attach = to;
    }
}

/// Starts the session and reader threads of a client that completed the
/// handshake, and registers it with the router. `reader` keeps any bytes the
/// client sent after `Attach`.
#[expect(
    clippy::too_many_arguments,
    reason = "the handshake's results, each passed on once; a struct would only rename them"
)]
pub(crate) fn start(
    window: WindowId,
    attach: AttachTo,
    launch: Option<LaunchSpec>,
    session_bus: Option<String>,
    stream: &SharedStream,
    reader: FrameReader<SharedStream>,
    router: &Sender<RouterMsg>,
    epoch: Instant,
    budget: QueueBudget,
    latency: Arc<KeyStamps>,
) -> io::Result<()> {
    let (out_tx, inbox) = outbox(budget);
    let (wake_tx, wake_rx) = bounded(1);
    let (ctl_tx, ctl_rx) = bounded(CONTROL_QUEUE);
    let damage = Arc::new(ClientDamage::new(wake_tx));
    let session = Session::new(
        window,
        stream.clone(),
        inbox,
        ctl_rx,
        wake_rx,
        Arc::clone(&damage),
        epoch,
        latency,
        router.clone(),
    );
    let session = thread::Builder::new()
        .name(format!("jetty-session-{}", window.get()))
        .spawn(move || session.run())?;
    let link = ClientLink {
        window,
        out: out_tx.clone(),
        damage,
        hangup: Hangup::socket(stream.clone()),
        attach,
        launch: launch.map(Box::new),
        session_bus,
        show_overview: false,
        handoff: false,
        session,
    };
    if router.send(RouterMsg::Attach(link)).is_err() {
        // The router has ended: the server is exiting.
        stream.shutdown();
        return Ok(());
    }
    let reader_router = router.clone();
    let spawned = thread::Builder::new()
        .name(format!("jetty-client-read-{}", window.get()))
        .spawn(move || read_loop(window, reader, &reader_router, &ctl_tx, &out_tx));
    if let Err(e) = spawned {
        let _ = router.send(RouterMsg::ClientGone(window));
        return Err(e);
    }
    Ok(())
}

/// Reports the client gone when dropped, so even a panicking reader thread
/// lets the router detach the client.
struct GoneOnDrop<'a> {
    window: WindowId,
    router: &'a Sender<RouterMsg>,
}

impl Drop for GoneOnDrop<'_> {
    fn drop(&mut self) {
        let _ = self.router.send(RouterMsg::ClientGone(self.window));
    }
}

/// The notice for a client message the server ignored: `why` is a cap refusal (naming the message) or a
/// validation error.
fn invalid_notice(why: &impl std::fmt::Display) -> ServerMsg {
    ServerMsg::notice(format!("ignored an invalid message: {why}"))
}

/// Decodes and validates client messages until the connection ends, then
/// reports the client gone. A value over its cap ([`cap_refusal`]) or a message the validator refuses is ignored
/// with a notice; a malformed or oversized frame drops the client.
fn read_loop(
    window: WindowId,
    mut reader: FrameReader<SharedStream>,
    router: &Sender<RouterMsg>,
    ctl: &Sender<Control>,
    out: &Outbox,
) {
    let _span = tracing::info_span!("client", window = window.get()).entered();
    let _gone = GoneOnDrop { window, router };
    loop {
        let msg = match reader.read_msg::<ClientMsg>() {
            Ok(Some(m)) => m,
            Ok(None) => break,
            Err(e) if cap_refusal(&e).is_some() => {
                // A value over its cap in a well-formed frame: the reader consumed the frame, so the message is
                // ignored with the notice an invalid one gets and the connection reads on.
                tracing::debug!(error = %e, "over-cap client message ignored");
                if !out.msg(invalid_notice(&e)) {
                    break;
                }
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                // A frame that does not decode (or is too long): the client
                // is dropped for it, which is worth a line at the default level.
                tracing::warn!(error = %e, "dropping a client: undecodable frame");
                break;
            }
            Err(e) => {
                tracing::debug!(error = %e, "client read ended");
                break;
            }
        };
        if let Err(e) = validate_client_msg(&msg) {
            tracing::debug!(error = %e, "invalid client message ignored");
            if !out.msg(invalid_notice(&e)) {
                break;
            }
            continue;
        }
        let delivered = match msg {
            ClientMsg::Pace { refresh_hz } => ctl.send(Control::Pace(refresh_hz)).is_ok(),
            ClientMsg::FrameDone { seq, draw_ms } => {
                ctl.send(Control::FrameDone { seq, draw_ms }).is_ok()
            }
            // Only the handshake acts on these.
            ClientMsg::Hello { .. } | ClientMsg::Attach { .. } => true,
            // The router handles the rest.
            other @ (ClientMsg::Paste { .. }
            | ClientMsg::PasteRaw { .. }
            | ClientMsg::Resize { .. }
            | ClientMsg::Scroll { .. }
            | ClientMsg::ScrollToBottom { .. }
            | ClientMsg::Mouse { .. }
            | ClientMsg::NewTab { .. }
            | ClientMsg::Split { .. }
            | ClientMsg::CloseTerminal { .. }
            | ClientMsg::CloseTab { .. }
            | ClientMsg::CloseUnlessRunning(_)
            | ClientMsg::Focus { .. }
            | ClientMsg::SelectTab { .. }
            | ClientMsg::MoveTab { .. }
            | ClientMsg::RenameTab { .. }
            | ClientMsg::ReopenClosed { .. }
            | ClientMsg::QuitAll
            | ClientMsg::Detach
            | ClientMsg::SetRatio { .. }
            | ClientMsg::MoveTabToNewWindow { .. }
            | ClientMsg::DropTabOutside { .. }
            | ClientMsg::ClaimDroppedTab { .. }
            | ClientMsg::ToggleScratch
            | ClientMsg::PromoteScratch
            | ClientMsg::Launch { .. }
            | ClientMsg::SetPrefs(_)
            | ClientMsg::SetJettyMode { .. }
            | ClientMsg::SwitchWorkspace { .. }
            | ClientMsg::RenameWorkspace { .. }
            | ClientMsg::MoveTabToWorkspace { .. }
            | ClientMsg::MoveTerminalToWorkspace { .. }
            | ClientMsg::MarkSeen { .. }
            | ClientMsg::ActivityOutput { .. }
            | ClientMsg::Consent { .. }
            | ClientMsg::SubscribeOverview { .. }
            | ClientMsg::Preview { .. }
            | ClientMsg::Reveal { .. }
            | ClientMsg::SetAttention { .. }
            | ClientMsg::WindowFocused { .. }
            | ClientMsg::ShowOverview { .. }
            | ClientMsg::DesktopServices { .. }
            | ClientMsg::Key { .. }
            | ClientMsg::Text { .. }
            | ClientMsg::FocusReport { .. }
            | ClientMsg::SelectRange { .. }
            | ClientMsg::Span { .. }
            | ClientMsg::Search { .. }
            | ClientMsg::SearchVisible { .. }
            | ClientMsg::ScrollTo { .. }
            | ClientMsg::ScrollToOffset { .. }
            | ClientMsg::MarkAllSeen
            | ClientMsg::PromotePane { .. }
            | ClientMsg::EndWorkspace { .. }
            | ClientMsg::RaiseWorkspace { .. }
            | ClientMsg::AnswerHeld { .. }
            | ClientMsg::MoveTerminalToNewWindow { .. }
            | ClientMsg::LinkAt { .. }
            | ClientMsg::Sync { .. }) => router.send(RouterMsg::FromClient(window, other)).is_ok(),
        };
        if !delivered {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
