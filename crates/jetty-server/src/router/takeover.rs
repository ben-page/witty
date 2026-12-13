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
//!   paused after its batch, under one shared bound (each pause runs on its own thread: the slowest bounds the wait,
//!   `PAUSE_WAIT`); every writer then wrote anything queued meanwhile. Both writer waits share one `PAUSE_WAIT`
//!   deadline (input left in a writer would be lost when this server exits; a terminal still holding some at the
//!   deadline aborts). The layouts were saved once and their saver is held. From here on no window input reaches a
//!   terminal and nothing starts one: every command but `Sync` and `Detach` is dropped, no re-run is typed, no mouse
//!   release is written for a press lost meanwhile (after an abort it is), a window that attaches waits until the
//!   upgrade ends, a tab waiting for its placement waits too (its deadline and its repo lookup's answer are held), and
//!   any other start is refused (`Router::apply`). The thread answers the new server's `Hello` and sends the state
//!   part.
//! - **`AwaitingReady`**: the state part is sent; the new server takes the terminals from the keeper and builds them.
//! - **`Released`**: `Ready` came. The listeners stopped accepting with their socket files kept, then every window
//!   was sent `Relaunch` and given `RELAUNCH_FLUSH` to read it (one that relaunches at once waits in the socket's
//!   queue for the new server), and `Released` sent (bounded); the router then ends
//!   without dropping anything (`RouterEnd::HandedOver`), and the process exits 0: no terminal is ended, no state
//!   saved, and a tab still waiting for its placement is not placed.
//!
//! Every stage before `Ready` is bounded by `Intervals::takeover_wait` (`TAKEOVER_STATE_WAIT`), from the request to
//! the state part sent, then to `Ready`. An abort (a bound passing, the new server's `Abort`, the channel closing or
//! anything it sends out of turn, a pause or a copy failing, a writer still holding input, a re-run waiting, a stop
//! asked) shuts the
//! channel down, so the new server exits, then resumes the readers, lets the saver go on, answers the windows that
//! waited and tells every window `UpgradeAborted`. After `Ready`, a bound passing is a plain exit: the new server
//! owns everything.
//!
//! The router does no I/O on the channel: the thread's reads and writes end when it shuts the channel down.

mod incoming;
mod new;
mod old;
mod peer;

use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;
use jetty_core::{LayoutCodec, TerminalContext, TerminalId};
use jetty_platform::SeqStream;
use jetty_protocol::{ClientMsg, WirePath};

use super::placement::PendingTab;
use super::{Router, RouterMsg};
use crate::ServerLocks;
use crate::client::ClientLink;
pub(crate) use incoming::IncomingEvent;
pub(crate) use peer::PeerEvent;

/// How long the router waits for the takeover thread to have sent `Released`.
const RELEASED_WAIT: Duration = Duration::from_secs(1);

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
    /// What the takeover thread reports into: the router's inbox.
    tx: Sender<RouterMsg>,
    /// The locks to hand over; `None`: this server refuses an upgrade.
    locks: Option<ServerLocks>,
    /// The layouts as bytes; `None`: this server refuses an upgrade, and as an upgrade's new server reads no layout
    /// it is sent.
    codec: Option<Arc<dyn LayoutCodec>>,
    /// As an upgrade's new server, the takeover under way, until `Released` and the listeners (see `new`).
    incoming: Option<new::Incoming>,
    /// As an upgrade's new server, it gave up: the router ends without dropping anything.
    aborted: bool,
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
    ) -> Self {
        Self {
            state: TakeoverState::Idle,
            current: None,
            last_id: 0,
            waiting: Vec::new(),
            placements: Vec::new(),
            tx,
            locks,
            codec,
            incoming: None,
            aborted: false,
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

    /// Whether this server is an upgrade's new server that has not taken over yet.
    pub(super) fn is_incoming(&self) -> bool {
        self.incoming.is_some()
    }

    /// Whether this server, an upgrade's new server, gave up: the router ends.
    pub(super) fn aborted(&self) -> bool {
        self.aborted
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

    /// Whether `msg` is dropped: while a handoff runs, everything but `Sync` (answered, so a window can still tell
    /// what was handled) and `Detach` (a window leaving).
    pub(super) fn drops(&self, msg: &ClientMsg) -> bool {
        self.is_active() && !matches!(msg, ClientMsg::Sync { .. } | ClientMsg::Detach)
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
        }
    }
}

#[cfg(test)]
mod tests;
