//! An upgrade (ADR-0037, "The handoff"): an older server hands its terminals, their screens, the workspaces, its
//! listeners and its locks to a newer build's server, which the keeper paired it with over a socketpair, relaunches
//! its windows as the newer build, and exits. The router decides on either side: the older server's is `old`, its
//! takeover thread (`peer`) speaking the protocol; the newer server's is `new` (with its fallback steps), its
//! takeover thread `incoming`. The rest of this page is the older server's side.
//!
//! The older server's states ([`TakeoverState`]):
//! - **`Idle`**: serving as usual.
//! - **`Paused`**: the keeper asked (`HandoffRequested`), and no re-run waited to be typed (one would be lost when this
//!   server exits: it refuses). Every window was told `Upgrading` first, so each shows the overlay while the turn
//!   blocks; the mouse releases owed were written; every writer wrote the input it held; every terminal's reader was
//!   paused after its batch, under one shared bound (every reader is asked, then each waited for until `PAUSE_WAIT`
//!   past the writers' deadline: the slowest bounds the wait, and no thread is started); every writer then wrote
//!   anything queued meanwhile. Both writer waits share one `PAUSE_WAIT`
//!   deadline (input left in a writer would be lost when this server exits; a terminal still holding some at the
//!   deadline aborts). The layouts were saved once and their saver is held. From here on no window input reaches a
//!   terminal, a scroll or a resize still waiting for one on its window's session is held there, not waited for
//!   (`crate::term_op::OpTurn`), nothing starts a terminal and nothing is saved: every window command but `Detach` is
//!   held in arrival order (`held`: at most `HELD_COMMANDS` commands and `MAX_PASTE` bytes of text per window, the rest
//!   dropped), a `Sync` waits behind its window's held commands (with none, it is answered), a window that leaves takes
//!   its held commands with it, a terminal's exit is held (it stays listed, so the terminals the new server takes stay
//!   whole, and no Recently closed save is queued), a late orphan (see `restore`) is held with its descriptors and exit
//!   code, neither taken over nor closed, no re-run is typed, no mouse release is written for a press lost meanwhile
//!   (after an abort it is), a window that attaches waits until the upgrade ends, a tab waiting for its placement waits
//!   too (its deadline and its repo lookup's answer are held), and any other start is refused (`Router::apply`). The
//!   thread answers the new server's `Hello` and sends the state part.
//! - **`AwaitingReady`**: the state part is sent; the new server takes the terminals from the keeper and builds them.
//! - **`Released`**: `Ready` came. The takeover thread closed the control socket before it said so, and opens it again
//!   if an abort came first. The listeners stopped accepting with their socket files kept, the open questions of agents
//!   ended and the messages between agents were saved (`Released` waits for it, `MESSAGES_WAIT`), then every window,
//!   and every window that waited to attach, was sent `Relaunch` (without the layout, one window; the others
//!   `WindowClosed`; a tray helper that waited is cut) and given `RELAUNCH_FLUSH` to read it (one that relaunches at
//!   once waits in the socket's queue for the new server), and `Released` sent (bounded); the router then ends
//!   without dropping anything (`RouterEnd::HandedOver`), and the process exits 4 (`SERVER_HANDED_OVER`): no
//!   terminal is ended, no other state saved, a tab still waiting for its placement is not placed, and what was held is
//!   dropped, but a click that keeps agents from exchanging messages, which those saves have (the new server closes a
//!   program this one reaped meanwhile, from its pidfd; a held orphan is one of the terminals it took from the keeper,
//!   so only the copies here go).
//!
//! Every stage before `Ready` is bounded by `Intervals::takeover_wait` (`TAKEOVER_STATE_WAIT`), from the request to the
//! state part sent, then to `Ready`. An abort (a bound passing, the new server's `Abort`, the channel closing or
//! anything it sends out of turn, a pause or a copy failing, a writer still holding input, a re-run waiting, a stop
//! asked) shuts the channel down, so the new server exits, then lets the scrolls and resizes held on the sessions run,
//! resumes the readers, lets the saver go on, applies the held exits, each as of the turn it came in, and takes the
//! held orphans over (the keeper, which counts them as this server's, would not hand them over again). The held
//! commands are then replayed in arrival order, one per turn as if they had just come, before the router reads its
//! inbox again (the placement and mouse-release timers wait meanwhile); then every window is told `UpgradeAborted`, the
//! windows that waited attach, the tabs that waited are placed, and those windows' own held commands follow. A stop
//! applies the held exits while no terminal may start yet, closes the held orphans in the keeper, and drops the held
//! commands, the waiting windows and the waiting tabs, so it serves nothing and starts nothing on its way out. After
//! `Ready`, a bound passing is a plain exit: the new server owns everything.
//!
//! Before it shuts the channel down, the router says `Abort` on it (an abort before the takeover thread runs only
//! closes it: the new server still waits for an answer to `Hello`). The new server may have said `Ready` by then, and a
//! channel that only closed, followed by this process's exit, reads to it as a lost `Released`: it would take over
//! after a stop (#671). After a crash, which says nothing, that reading is right.
//!
//! The router does no other I/O on the channel, and that send never waits: the thread's reads and writes end when it
//! shuts the channel down.

mod abort;
pub(super) mod held;
mod incoming;
mod new;
mod old;
mod peer;

use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use witty_core::messaging::AgentProcess;
use witty_core::{LayoutCodec, TerminalContext, TerminalId, WindowId};
use witty_platform::{SeqStream, proc_identity};
use witty_protocol::{ClientMsg, WirePath};

use super::placement::PendingTab;
use super::{Router, RouterMsg};
use crate::client::ClientLink;
use crate::{Orphan, ServerLocks};
pub(crate) use incoming::IncomingEvent;
pub(crate) use peer::PeerEvent;

/// At most this many commands are held per window while a handoff runs; later ones are dropped (see `held`).
pub(super) const HELD_COMMANDS: usize = 64;

/// How long the router waits for the takeover thread to have sent `Released`.
const RELEASED_WAIT: Duration = Duration::from_secs(1);

/// Server process `pid` as the last save of the messages between agents names it (`SavedMailbox::handed_over_by`): the
/// older server writes its own, and the new one compares it with the process it takes over from. `None` when its start
/// time cannot be read; the save is then taken for an older copy.
pub(super) fn server_process(pid: u32) -> Option<AgentProcess> {
    let start_ticks = proc_identity(pid)?.start_ticks;
    Some(AgentProcess { pid, start_ticks })
}

/// What reaches the router about an upgrade.
pub(crate) enum TakeoverMsg {
    /// The keeper asks this server to hand itself to a newer build's server (`HandoffRequested`).
    Requested {
        /// The newer client program's path (OS bytes): each window relaunches as it.
        client: Vec<u8>,
        /// This server's end of the channel to the new server.
        channel: OwnedFd,
    },
    /// The takeover thread of handoff `id` reports. A report of an earlier handoff is stale and ignored.
    Peer {
        /// The handoff.
        id: u64,
        /// What happened.
        event: PeerEvent,
    },
    /// This server is an upgrade's new server: its takeover thread of takeover `id` reports (see `new`).
    Incoming {
        /// The takeover.
        id: u64,
        /// What happened.
        event: IncomingEvent,
    },
    /// The commands of the windows served when a handoff aborted, `why`, were replayed: every window is told, then
    /// the windows that waited attach and the tabs that waited are placed. Queued by the router itself, never sent.
    Replayed {
        /// Why the handoff aborted.
        why: String,
    },
}

/// Where an upgrade stands (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TakeoverState {
    Idle,
    Paused,
    AwaitingReady,
    Released,
}

/// The router's upgrade: its state, the handoff under way, and the windows waiting for it to end.
pub(super) struct Takeover {
    state: TakeoverState,
    current: Option<Handoff>,
    /// The id of the last handoff begun.
    last_id: u64,
    /// Windows that attached while a handoff ran, answered once it ends.
    waiting: Vec<ClientLink>,
    /// Tabs whose repo lookup was answered while a handoff ran, placed once it ends.
    placements: Vec<(PendingTab, TerminalContext)>,
    /// What arrived while a handoff ran: the windows' commands, the terminals' exits and the late orphans.
    held: held::Held,
    /// After an abort, what the router handles before it reads its inbox again, in order (see the module docs).
    replay: VecDeque<RouterMsg>,
    /// What the takeover thread reports into: the router's inbox.
    tx: Sender<RouterMsg>,
    /// The locks to hand over; `None`: this server refuses an upgrade.
    locks: Option<ServerLocks>,
    /// The layouts as bytes; `None`: this server refuses an upgrade, and as an upgrade's new server reads no layout
    /// it is sent.
    codec: Option<Arc<dyn LayoutCodec>>,
    /// As an upgrade's new server, the takeover under way, until `Released` and the listeners (see `new`).
    incoming: Option<new::Incoming>,
    /// Called on the takeover thread after the new server's `Hello` (`ServerConfig::takeover_hold`, a test seam).
    hold: Option<Arc<dyn Fn() + Send + Sync>>,
    /// As an upgrade's new server, it gave up: the router ends without dropping anything.
    aborted: bool,
    /// As an upgrade's new server, it took over with a stop asked after `Released`: the router stops now.
    stop_due: bool,
}

/// A handoff under way.
struct Handoff {
    id: u64,
    /// The newer client program, each window's relaunch.
    exe: WirePath,
    /// The channel, shared with the takeover thread: shut down to end it.
    channel: Arc<SeqStream>,
    /// When the current stage's bound passes.
    deadline: Instant,
    /// The terminals paused, resumed on an abort.
    paused: Vec<TerminalId>,
    thread: peer::Thread,
}

impl Takeover {
    pub(super) fn new(
        tx: Sender<RouterMsg>,
        locks: Option<ServerLocks>,
        codec: Option<Arc<dyn LayoutCodec>>,
        hold: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Self {
        Self {
            state: TakeoverState::Idle,
            current: None,
            last_id: 0,
            waiting: Vec::new(),
            placements: Vec::new(),
            held: held::Held::default(),
            replay: VecDeque::new(),
            tx,
            locks,
            codec,
            incoming: None,
            hold,
            aborted: false,
            stop_due: false,
        }
    }

    /// Whether a handoff runs and has not handed over, or this server takes over from an older one and has not
    /// taken over yet: this server serves no input and starts no terminal.
    pub(super) fn is_active(&self) -> bool {
        matches!(
            self.state,
            TakeoverState::Paused | TakeoverState::AwaitingReady
        ) || self.incoming.is_some()
    }

    /// Whether this server, as the older one, runs a handoff that has not handed over: what arrives is held.
    pub(super) fn handing_over(&self) -> bool {
        matches!(
            self.state,
            TakeoverState::Paused | TakeoverState::AwaitingReady
        )
    }

    /// Whether this server is an upgrade's new server that has not taken over yet.
    pub(super) fn is_incoming(&self) -> bool {
        self.incoming.is_some()
    }

    /// Whether this server, an upgrade's new server, gave up: the router ends.
    pub(super) fn aborted(&self) -> bool {
        self.aborted
    }

    /// Whether a stop kept while taking over (see `new`) is due now that this server listens; asked once.
    pub(super) fn take_stop_due(&mut self) -> bool {
        std::mem::take(&mut self.stop_due)
    }

    /// Whether this server handed itself over: the router ends.
    pub(super) fn handed_over(&self) -> bool {
        self.state == TakeoverState::Released
    }

    /// When the current stage's bound passes, while a handoff runs.
    pub(super) fn deadline(&self) -> Option<Instant> {
        let old = self
            .current
            .as_ref()
            .filter(|_| self.is_active())
            .map(|h| h.deadline);
        old.or_else(|| self.incoming.as_ref().and_then(new::Incoming::deadline))
    }

    /// Whether window `w`'s `msg` goes to [`hold`](Self::hold) instead of being handled: while a handoff runs, every
    /// command but `Detach` (a window leaving), and a `Sync` only behind commands of its window held, or from a window
    /// waiting to attach (answered once it has; any other is answered at once, so a window can tell what was handled).
    pub(super) fn holds(&self, w: WindowId, msg: &ClientMsg) -> bool {
        if !self.is_active() {
            return false;
        }
        match msg {
            ClientMsg::Detach => false,
            ClientMsg::Sync { .. } => {
                self.held.holds_for(w) || self.waiting.iter().any(|l| l.window == w)
            }
            _ => true,
        }
    }

    /// Holds window `w`'s `msg` until the handoff ends, within the window's bounds (see `held`). An upgrade's new
    /// server serves no window before it took over: it drops it.
    pub(super) fn hold(&mut self, w: WindowId, msg: ClientMsg) {
        if self.handing_over() {
            self.held.hold(w, msg);
        } else {
            tracing::debug!(window = w.get(), "a command before the takeover; dropped");
        }
    }

    /// A window closed during the upgrade or its replay, before its held tab could be placed.
    pub(super) fn forget_placements(&mut self, w: WindowId) {
        self.placements.retain(|(tab, _)| tab.window != w);
    }

    /// Window `w` left: what it holds goes with it, and if it waited to attach, it no longer does.
    pub(super) fn forget_window(&mut self, w: WindowId) {
        self.held.forget_window(w);
        self.replay
            .retain(|m| !matches!(m, RouterMsg::FromClient(x, _) if *x == w));
        if let Some(i) = self.waiting.iter().position(|l| l.window == w) {
            self.waiting.remove(i).hangup.shutdown();
        }
    }

    /// Terminal `t` exited with `code` at `at` while a handoff runs: applied after an abort or a stop, as of `at`;
    /// dropped on success.
    pub(super) fn defer_exit(&mut self, t: TerminalId, code: Option<i32>, at: super::Moment) {
        self.held.defer_exit(t, code, at);
    }

    /// The keeper handed over `orphan` while a handoff runs: kept until it ends (see `Router::end_handoff`); its copies
    /// are dropped on success.
    pub(super) fn hold_orphan(&mut self, orphan: Orphan) {
        self.held.hold_orphan(orphan);
    }

    /// Whether an abort's replay is under way: the timers that serve what waited (placements, mouse releases) wait
    /// for its end, so they come after the held commands and `UpgradeAborted`.
    pub(super) fn replaying(&self) -> bool {
        !self.replay.is_empty()
    }

    /// The next message an abort left to handle before the inbox (see the module docs).
    pub(super) fn next_replayed(&mut self) -> Option<RouterMsg> {
        self.replay.pop_front()
    }

    /// `link` to attach now, or `None` when it waits for the handoff under way to end.
    pub(super) fn hold_attach(&mut self, link: ClientLink) -> Option<ClientLink> {
        if self.is_active() {
            tracing::info!(
                window = link.window.get(),
                "a window attaches during an upgrade; it waits"
            );
            self.waiting.push(link);
            return None;
        }
        Some(link)
    }

    /// Tab `p` and its repo lookup's answer `ctx` to place now, or `None` when they wait for the handoff under way
    /// to end.
    pub(super) fn hold_placement(
        &mut self,
        p: PendingTab,
        ctx: TerminalContext,
    ) -> Option<(PendingTab, TerminalContext)> {
        if self.is_active() {
            self.placements.push((p, ctx));
            return None;
        }
        Some((p, ctx))
    }

    /// The handoff `id` names, if it is the one under way.
    fn current(&mut self, id: u64) -> Option<&mut Handoff> {
        self.current.as_mut().filter(|h| h.id == id)
    }
}

#[cfg(test)]
impl Takeover {
    /// A handoff under way as far as [`is_active`](Self::is_active) tells, with no channel and no thread: what a
    /// test outside this module needs; [`Router::abort_takeover`] ends it.
    pub(super) fn set_paused(&mut self) {
        self.state = TakeoverState::Paused;
    }
}

impl Router {
    /// Tells the keeper, once, whether this server can hand itself over (`ServerInfo`), so a newer window offers
    /// Upgrade… only for a server that can, and Restart Now… for any other: as it starts serving, or, as an
    /// upgrade's new server, once it took over (it holds nothing to hand over before).
    pub(in crate::router) fn tell_keeper_what_it_can_hand_over(&self) {
        let can = self.can_hand_over();
        if !can {
            tracing::info!(
                "this server cannot hand itself to a newer build: windows offer Restart Now"
            );
        }
        self.terminals.keeper().can_hand_over(can);
    }

    /// Handles an upgrade's message (see the module docs).
    pub(in crate::router) fn takeover_msg(&mut self, msg: TakeoverMsg) {
        match msg {
            TakeoverMsg::Requested { client, channel } => {
                self.begin_takeover(client, SeqStream::from(channel));
            }
            TakeoverMsg::Peer { id, event } => {
                let wait = self.intervals.takeover_wait;
                let now = self.now.at;
                let Some(handoff) = self.takeover.current(id) else {
                    tracing::debug!(id, ?event, "a report of an upgrade that ended");
                    return;
                };
                match event {
                    PeerEvent::StateSent => {
                        handoff.deadline = now + wait;
                        self.takeover.state = TakeoverState::AwaitingReady;
                        tracing::info!("the state is sent; waiting for the new server");
                    }
                    PeerEvent::Ready { kept_layout } => self.release_to_new_server(kept_layout),
                    PeerEvent::Failed(why) => self.abort_takeover(&why),
                }
            }
            TakeoverMsg::Incoming { id, event } => self.incoming_event(id, event),
            TakeoverMsg::Replayed { why } => self.finish_abort(&why),
        }
    }
}

#[cfg(test)]
mod tests;
