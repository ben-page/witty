//! Per-client wiring: the shared socket, the reader thread, and the channels
//! between the reader, the router and the session thread.
//!
//! Message paths:
//! - reader → session (`Control`, bounded): `Pace` and `FrameDone` go straight
//!   to the pacer without a router hop. The channel is bounded so a client
//!   that floods acks while not reading its socket only blocks its own reader.
//! - reader → router (`RouterMsg`, unbounded): every other command.
//! - router → session ([`Outbox`]): views, replies, visibility, queries and
//!   `Sync`s.
//!   The router never blocks on a slow client. Workspace views, the workspace list, the
//!   Recently closed list, the Overview and busy flags are coalesced: a newer one replaces one
//!   not yet written, so a client that reads slowly (or not at all) gets the latest of each.
//!   Program notifications wait beside them and are written just before the
//!   Overview, so no Overview queued after a notification overtakes it.
//!   Every other message is counted, and so is a query or a `Sync`, from its
//!   hand-over until the session has written its answer or its `Synced`; a
//!   client whose backlog is over [`MAX_QUEUED_BYTES`] or [`MAX_QUEUED_MSGS`]
//!   is refused and dropped by the router, so a client that stops reading
//!   cannot grow the server without bound.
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
    WorkspaceView, cap_refusal, validate_client_msg,
};
use jetty_term::ports::SharedTerm;
use parking_lot::Mutex;

use crate::damage::ClientDamage;
use crate::latency::KeyStamps;
use crate::query::Query;
use crate::router::RouterMsg;
use crate::session::Session;

/// Most `Pace`/`FrameDone` messages queued between reader and session.
const CONTROL_QUEUE: usize = 256;

/// Most bytes (text plus [`queued_size`] overhead) of counted messages
/// queued for one client before it is dropped.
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

/// What every counted message or query weighs against the bytes budget on
/// top of the text it holds. A boxed `Query` is larger than this; the message
/// budget (`QueueBudget::msgs`) still bounds how many are held.
const QUEUED_OVERHEAD: usize = 64;

/// What a queued message weighs against the budgets: its text plus a
/// per-message overhead.
pub(crate) fn queued_size(msg: &ServerMsg) -> usize {
    QUEUED_OVERHEAD
        + match msg {
            ServerMsg::SelectedText { text } => text.len(),
            ServerMsg::Notice { text } | ServerMsg::UpgradeAborted { text } => text.len(),
            ServerMsg::Relaunch { exe, args } => {
                exe.len() + args.iter().map(|a| a.len()).sum::<usize>()
            }
            ServerMsg::TerminalNotification(n) => {
                n.body.len() + n.title.as_ref().map_or(0, |t| t.len())
            }
            // Weighed by the overhead alone.
            ServerMsg::Welcome { .. }
            | ServerMsg::Incompatible { .. }
            | ServerMsg::Workspace(_)
            | ServerMsg::TermUpdate(_)
            | ServerMsg::ClosedSessions(_)
            | ServerMsg::ForegroundBusy { .. }
            | ServerMsg::WindowClosed
            | ServerMsg::OpenWindow { .. }
            | ServerMsg::TabDropOffered { .. }
            | ServerMsg::Workspaces(_)
            | ServerMsg::RepoOffer { .. }
            | ServerMsg::Activity { .. }
            | ServerMsg::ActivityOutput { .. }
            | ServerMsg::ConsentRequest(_)
            | ServerMsg::Overview(_)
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
            | ServerMsg::Synced { .. }
            | ServerMsg::Upgrading => 0,
        }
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

/// What a query weighs against the budgets until it is answered: the text it
/// holds plus the per-message overhead.
fn query_size(q: &Query) -> usize {
    QUEUED_OVERHEAD + q.held()
}

/// What the router sends a session thread.
pub(crate) enum Outgoing {
    /// Write this message now (not paced).
    Msg(ServerMsg),
    /// The terminals now visible; newly visible ones get a full update.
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
    /// Write `Synced { id }` once every query handed over before it is
    /// answered (see `crate::session`).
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
        self.queued_bytes
            .fetch_sub(queued_size(msg), Ordering::Relaxed);
        self.queued_msgs.fetch_sub(1, Ordering::Relaxed);
    }

    /// Stops counting query `q`, whose answer the session has written.
    pub(crate) fn uncount_query(&self, q: &Query) {
        self.queued_bytes
            .fetch_sub(query_size(q), Ordering::Relaxed);
        self.queued_msgs.fetch_sub(1, Ordering::Relaxed);
    }

    /// Holds the slot until the returned guard drops: a router that queues a
    /// view, list, Overview or message meanwhile waits for it.
    #[cfg(test)]
    pub(crate) fn hold(&self) -> impl Sized + '_ {
        self.slot.lock()
    }

    /// How many counted messages and queries are queued.
    #[cfg(test)]
    pub(crate) fn queued_msgs(&self) -> usize {
        self.queued_msgs.load(Ordering::Relaxed)
    }

    /// Forgets busy flags of terminals not in `keep`.
    fn retain_busy(&self, keep: &[TerminalId]) {
        self.slot.lock().busy.retain(|t, _| keep.contains(t));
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
                if self.latest.over_budget() {
                    return false;
                }
                let size = queued_size(&ServerMsg::TerminalNotification(n.clone()));
                self.latest.queued_bytes.fetch_add(size, Ordering::Relaxed);
                self.latest.queued_msgs.fetch_add(1, Ordering::Relaxed);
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
            | ServerMsg::UpgradeAborted { .. }) => {
                drop(slot);
                if self.latest.over_budget() {
                    return false;
                }
                self.latest
                    .queued_bytes
                    .fetch_add(queued_size(&other), Ordering::Relaxed);
                self.latest.queued_msgs.fetch_add(1, Ordering::Relaxed);
                return self.tx.send(Outgoing::Msg(other)).is_ok();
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
        if self.latest.over_budget() {
            return false;
        }
        self.latest
            .queued_bytes
            .fetch_add(query_size(&q), Ordering::Relaxed);
        self.latest.queued_msgs.fetch_add(1, Ordering::Relaxed);
        self.tx.send(Outgoing::Query(Box::new(q))).is_ok()
    }

    /// Hands a `Sync { id }` to the session, which writes `Synced { id }` once
    /// every query handed over before it is answered: after everything queued
    /// before it, unlike a message, which overtakes a running query. Counted
    /// like a query until the `Synced` is written. Returns false once the
    /// session has ended, or once the client's backlog is already over a
    /// budget: the caller drops it.
    pub(crate) fn sync(&self, id: u64) -> bool {
        if self.latest.over_budget() {
            return false;
        }
        let size = queued_size(&ServerMsg::Synced { id });
        self.latest.queued_bytes.fetch_add(size, Ordering::Relaxed);
        self.latest.queued_msgs.fetch_add(1, Ordering::Relaxed);
        self.tx.send(Outgoing::Sync(id)).is_ok()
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

    /// Replaces the visible set (see [`Outgoing::Show`]).
    pub(crate) fn show(&self, list: Vec<Shown>) {
        let _ = self.tx.send(Outgoing::Show(list));
    }

    /// Tells the session terminal `t` exited (see [`Outgoing::Forget`]). Costs
    /// nothing against the budgets, like a `Show`; a session that has ended
    /// needs no telling.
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
    /// The session thread, so the router can wait for a closing client's last
    /// message to be written before the server exits.
    pub(crate) session: thread::JoinHandle<()>,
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
mod tests {
    use super::*;

    #[test]
    fn a_configured_budget_limits_the_backlog() {
        let (out, _inbox) = outbox(QueueBudget {
            bytes: 2 * 1024 * 1024,
            msgs: QueueBudget::default().msgs,
        });
        let big = || ServerMsg::SelectedText {
            text: jetty_protocol::WireText::cut("x".repeat(1024 * 1024)),
        };
        // The check is on the backlog already queued: two messages (2 MiB
        // plus overhead) put it over, so the third is refused.
        assert!(out.msg(big()) && out.msg(big()));
        assert!(!out.msg(big()), "a third message is over 2 MiB");
    }

    #[test]
    fn stuck_client_overflows_and_is_refused() {
        let (out, _inbox) = outbox(QueueBudget::default());
        let big = || ServerMsg::SelectedText {
            text: jetty_protocol::WireText::cut("x".repeat(1024 * 1024)),
        };
        for i in 0..64 {
            assert!(out.msg(big()), "message {i} is accepted");
        }
        assert!(!out.msg(big()), "the 65th is refused");
    }

    #[test]
    fn taking_a_message_makes_room_for_the_next() {
        let (out, inbox) = outbox(QueueBudget::default());
        let big = || ServerMsg::SelectedText {
            text: jetty_protocol::WireText::cut("x".repeat(1024 * 1024)),
        };
        while out.msg(big()) {}
        assert!(!out.msg(big()), "full");
        let Ok(Outgoing::Msg(m)) = inbox.rx.try_recv() else {
            panic!("a queued message");
        };
        inbox.latest.uncount(&m);
        assert!(out.msg(big()), "room after the session took one");
        while let Ok(Outgoing::Msg(m)) = inbox.rx.try_recv() {
            inbox.latest.uncount(&m);
        }
        assert_eq!(inbox.latest.queued_bytes.load(Ordering::Relaxed), 0);
        assert_eq!(inbox.latest.queued_msgs.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn busy_flags_coalesce_per_terminal() {
        let (out, inbox) = outbox(QueueBudget::default());
        // Terminal 1 ends false, terminal 2 ends true.
        for i in 0..100u64 {
            let (term, busy) = if i % 2 == 0 {
                (1, i < 98)
            } else {
                (2, i < 100)
            };
            out.msg(ServerMsg::ForegroundBusy {
                term: term.into(),
                busy,
            });
        }
        assert_eq!(inbox.rx.len(), 1);
        let mut got = Vec::new();
        inbox.latest.take_into(&mut got);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(matches!(&got[0], ServerMsg::ForegroundBusy { term, busy: false } if term.0 == 1));
        assert!(matches!(&got[1], ServerMsg::ForegroundBusy { term, busy: true } if term.0 == 2));
    }

    #[test]
    fn workspaces_list_is_coalesced() {
        let (out, inbox) = outbox(QueueBudget::default());
        let list = |name: &str| {
            let mut s = WorkspaceSummary::default();
            s.name = jetty_protocol::WireChars::cut(name);
            vec![s]
        };
        out.workspaces(jetty_protocol::WireVec::cut(list("old")));
        out.workspaces(jetty_protocol::WireVec::cut(list("new")));
        assert_eq!(inbox.rx.len(), 1, "one Latest queued");
        let mut got = Vec::new();
        inbox.latest.take_into(&mut got);
        assert_eq!(
            got,
            vec![ServerMsg::Workspaces(jetty_protocol::WireVec::cut(list(
                "new"
            )))]
        );
    }

    #[test]
    fn overview_is_coalesced() {
        let (out, inbox) = outbox(QueueBudget::default());
        let view = |name: &str| {
            let mut w = jetty_protocol::OverviewWorkspace::default();
            w.name = jetty_protocol::WireChars::cut(name);
            let mut v = OverviewView::default();
            v.workspaces = [w].into();
            v
        };
        assert!(out.overview(view("old")));
        assert!(out.overview(view("new")));
        assert_eq!(inbox.rx.len(), 1, "one Latest queued");
        let mut got = Vec::new();
        inbox.latest.take_into(&mut got);
        assert_eq!(got, vec![ServerMsg::Overview(view("new"))]);
        drop(inbox);
        assert!(!out.overview(view("gone")), "the session has ended");
    }

    /// The session's writes, in order, for what `inbox` holds now.
    fn written(inbox: &Inbox) -> Vec<ServerMsg> {
        let mut got = Vec::new();
        while let Ok(o) = inbox.rx.try_recv() {
            match o {
                Outgoing::Msg(m) => got.push(m),
                Outgoing::Latest => inbox.latest.take_into(&mut got),
                Outgoing::Show(_)
                | Outgoing::Forget(_)
                | Outgoing::Close(_)
                | Outgoing::Query(_)
                | Outgoing::Sync(_) => {}
            }
        }
        got
    }

    #[test]
    fn a_notification_is_written_before_a_later_overview() {
        let (out, inbox) = outbox(QueueBudget::default());
        let view = |name: &str| {
            let mut w = jetty_protocol::OverviewWorkspace::default();
            w.name = jetty_protocol::WireChars::cut(name);
            let mut v = OverviewView::default();
            v.workspaces = [w].into();
            v
        };
        let mut n = jetty_protocol::NotificationView::default();
        n.body = jetty_protocol::WireChars::cut("done");
        // A view waits (its `Latest` queued, not yet written), then the
        // notification, then the view it caused.
        assert!(out.overview(view("before")));
        assert!(out.msg(ServerMsg::TerminalNotification(n.clone())));
        assert!(out.overview(view("after")));
        let got = written(&inbox);
        let at = |pred: &dyn Fn(&ServerMsg) -> bool| got.iter().position(pred);
        let note = at(&|m| matches!(m, ServerMsg::TerminalNotification(_)));
        let after = at(&|m| m == &ServerMsg::Overview(view("after")));
        assert!(note.is_some() && after.is_some(), "{got:?}");
        assert!(
            note < after,
            "notification after the view it caused: {got:?}"
        );
        // Counted while waiting, uncounted once taken.
        assert_eq!(inbox.latest.queued_msgs.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn busy_flags_of_departed_terminals_are_pruned() {
        let (out, inbox) = outbox(QueueBudget::default());
        for t in 1..=3u64 {
            out.msg(ServerMsg::ForegroundBusy {
                term: t.into(),
                busy: true,
            });
        }
        out.retain_busy(&[TerminalId::from(2)]);
        let mut got = Vec::new();
        inbox.latest.take_into(&mut got);
        assert_eq!(got.len(), 1, "{got:?}");
    }
}
