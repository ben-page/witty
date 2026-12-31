//! The queue from the router to one window, including the views it coalesces and the backlog it counts.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::Mutex;
use witty_core::TerminalId;
use witty_protocol::{
    MAX_CLOSED_SESSIONS, MAX_WORKSPACES, NotificationView, OverviewView, ServerMsg, SessionView,
    WireVec, WorkspaceSummary, WorkspaceView, encoded_len,
};
use witty_term::ports::SharedTerm;

use crate::query::Query;
use crate::term_op::TermOp;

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

impl LatestSlot {
    /// A window forgets the size it sent when it sees a terminal leave. Preserve that absence across
    /// replacements, even when the terminal leaves and returns more than once before the session writes.
    fn replace_workspace(&mut self, mut view: WorkspaceView) {
        if let Some(previous) = self.workspace.take() {
            let old = previous.terminals.iter().map(|t| t.id);
            let new = view.terminals.iter().map(|t| t.id);
            view.resize_after_return = if old.clone().eq(new.clone()) {
                // The common case of a title or status change needs no allocation.
                previous.resize_after_return
            } else {
                // Only unmarked members have been present in every view since the last take. Select
                // from the newest view, so the list stays within the workspace cap and drops departed ids.
                let mut continuous: HashSet<_> = old.collect();
                for id in &previous.resize_after_return {
                    continuous.remove(id);
                }
                WireVec::cut(new.filter(|id| !continuous.contains(id)).collect())
            };
        }
        self.workspace = Some(view);
    }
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
            ServerMsg::Workspace(v) => slot.replace_workspace(v),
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
            | ServerMsg::ConsentWithdrawn { .. }
            | ServerMsg::Raise { .. }
            | ServerMsg::OpenOverview { .. }
            | ServerMsg::OverviewRequest(_)
            | ServerMsg::Span { .. }
            | ServerMsg::SearchResult { .. }
            | ServerMsg::NeedsYou { .. }
            | ServerMsg::WittyMode { .. }
            | ServerMsg::SearchMatches { .. }
            | ServerMsg::HandedOff
            | ServerMsg::QuickMatches { .. }
            | ServerMsg::AgentMessages { .. }
            | ServerMsg::Link { .. }
            | ServerMsg::Upgrading
            | ServerMsg::Relaunch { .. }
            | ServerMsg::UpgradeAborted { .. }
            | ServerMsg::Exiting
            | ServerMsg::CloseAsks { .. }
            | ServerMsg::GitEvent { .. }
            | ServerMsg::GitResult { .. }
            | ServerMsg::GitChanged { .. }
            | ServerMsg::Installed { .. }
            | ServerMsg::GitExpired { .. }
            | ServerMsg::LayoutPanels { .. }
            | ServerMsg::HostingResult { .. }
            | ServerMsg::ClipboardQuestion { .. }
            | ServerMsg::ClipboardWrite { .. }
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

#[cfg(test)]
mod tests;
