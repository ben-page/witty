//! The keeper (ADR-0037): the per-user process that holds a copy of every terminal's PTY master and a handle on its
//! program, so the programs outlive a server crash. The server registers each terminal it starts and tells the
//! keeper to close its copy whenever a terminal ends, by any way: a program the keeper still holds never gets its
//! hangup. [`NoKeeper`] stands in where there is none (tests, a `--foreground` run, another platform).

use std::os::fd::OwnedFd;

use crossbeam_channel::{Receiver, Sender};
use jetty_core::TerminalId;

use crate::router::{RouterMsg, TakeoverMsg};

/// What every window is told, once, when the keeper is gone while the server runs.
pub const KEEPER_LOST_NOTICE: &str =
    "Jetty can no longer keep your terminals through a crash; restart Jetty to restore it.";

/// The keeper, as the server uses it.
///
/// Contract: [`register`](Self::register) and [`close`](Self::close) never block the caller: each sends its message at
/// once without waiting, or queues it behind what waits to be sent (they are called on the router thread); failures are
/// logged, never returned, because a terminal must work without a keeper. Once the keeper is gone, both do nothing.
/// Every terminal registered is closed exactly once, whichever way it ends; a close of a terminal never registered is
/// harmless. [`take_orphans`](Self::take_orphans) and [`take_terminals`](Self::take_terminals) are the calls that wait,
/// each a bounded time: the first once, as the server starts, before the router runs; the second once in an upgrade, on
/// the new server's takeover thread. Any thread may call any method.
pub trait TerminalKeeper: Send + Sync {
    /// Has the keeper hold terminal `id`, whose program is `pid`: `fds` are close-on-exec copies of its PTY master
    /// and of a pidfd on `pid` (`TerminalIo::keeper_fds`), which the keeper now owns.
    fn register(&self, id: TerminalId, pid: u32, fds: (OwnedFd, OwnedFd));
    /// Terminal `id` is ending: the keeper closes its copy, so the program gets its hangup once the server's own
    /// copies close too. Sent before the server kills the terminal.
    fn close(&self, id: TerminalId);
    /// The terminals a server that exited left with the keeper, now this server's to take over, each with what the
    /// keeper held for it. Waits a bounded time for the keeper's answer and returns what came by then, and
    /// whether the list was whole.
    fn take_orphans(&self) -> TakenOrphans;
    /// Whether the keeper keeps the terminals registered with it now: its link is up, so the programs outlive this
    /// process and a server it restarts takes them over. When it does, a panic no terminal is blamed for ends
    /// none of them: the server exits as after a crash, leaving them to the keeper.
    fn keeps(&self) -> bool;
    /// The terminals of server `from`, the older server of an upgrade this server is the new one of (ADR-0037),
    /// each with what the keeper held for it: from now on this server's. Called once, on the takeover thread, after
    /// the older server stopped starting terminals; waits a bounded time. `Err` when the list is not known to be
    /// whole (the keeper did not end it in time, or is gone): the upgrade must not go on without terminals that may
    /// be missing. The default (a keeper without upgrades) cannot hand any over.
    ///
    /// # Errors
    /// [`TakeIncomplete`], as above.
    fn take_terminals(&self, from: u32) -> Result<Vec<Orphan>, TakeIncomplete> {
        let _ = from;
        Err(TakeIncomplete(
            "this keeper hands no terminals over".to_owned(),
        ))
    }
    /// Tells the keeper how the upgrade this server ran as the new server ended: `ok` when it took over, and a
    /// line for the user saying so (`TakeOverResult`). Never blocks, as [`register`](Self::register) does not. The
    /// default does nothing.
    fn takeover_result(&self, ok: bool, text: &str) {
        let _ = (ok, text);
    }
    /// Tells the keeper whether this server can hand itself to a newer build's server (`ServerInfo`): a newer
    /// window offers Upgrade… only for one that can, and Restart Now… for any other (ADR-0037). Called once, when
    /// the server knows: as it starts serving, or, as an upgrade's new server, once it took over. Never blocks, as
    /// [`register`](Self::register) does not. The default does nothing.
    fn can_hand_over(&self, can: bool) {
        let _ = can;
    }
}

/// The keeper's list of an upgrade's terminals is not known to be whole ([`TerminalKeeper::take_terminals`]), and
/// why.
#[derive(Debug, thiserror::Error)]
#[error("the keeper's list of terminals is incomplete: {0}")]
pub struct TakeIncomplete(pub String);

/// What [`TerminalKeeper::take_orphans`] brought: the orphans, and whether the keeper's list of them was whole.
#[derive(Debug)]
pub struct TakenOrphans {
    /// The orphans that came by the wait.
    pub orphans: Vec<Orphan>,
    /// The terminals whose programs ended after their server crashed and before any server took them over, as the
    /// keeper reported them by the wait (#439): the restore records each as closed, instead of offering its command
    /// again.
    pub ended: Vec<EndedOrphan>,
    /// `false` when the keeper's answer did not end in time or the keeper is gone: more orphans may come later, so
    /// the restore keeps the ids they may have free, saved or not (`Model::restore_reserving`).
    pub whole: bool,
}

/// A terminal a crashed server left with the keeper whose program ended before any server took it over, as the
/// keeper reported it (#439).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndedOrphan {
    /// The terminal's id.
    pub id: TerminalId,
    /// Its program's exit code; `None` for a program a signal ended, or one the keeper found already ended.
    pub code: Option<i32>,
}

/// A terminal a crashed server left with the keeper, handed to this server to take over.
#[derive(Debug)]
pub struct Orphan {
    /// The terminal's id, kept across the takeover.
    pub id: TerminalId,
    /// Its program.
    pub pid: u32,
    /// A copy of its PTY master.
    pub master: OwnedFd,
    /// A pidfd on its program.
    pub pidfd: OwnedFd,
    /// Its program's exit code, once the keeper reaps it: its parent died with the server that started it, so only
    /// the keeper can read it. `None` for a program a signal ended. Disconnected without a code when the keeper
    /// is gone.
    pub exit: Receiver<Option<i32>>,
}

/// No keeper: nothing is held, so nothing outlives the server. For tests, a `--foreground` run and platforms
/// without one.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoKeeper;

impl TerminalKeeper for NoKeeper {
    fn register(&self, _id: TerminalId, _pid: u32, _fds: (OwnedFd, OwnedFd)) {}

    fn close(&self, _id: TerminalId) {}

    fn take_orphans(&self) -> TakenOrphans {
        TakenOrphans {
            orphans: Vec::new(),
            ended: Vec::new(),
            whole: true,
        }
    }

    fn keeps(&self) -> bool {
        false
    }
}

/// Tells the router about the keeper connection: the adapter that speaks to the keeper holds one, from
/// [`RouterInbox::keeper_events`](crate::RouterInbox::keeper_events).
#[derive(Clone, Debug)]
pub struct KeeperEvents(Sender<RouterMsg>);

impl KeeperEvents {
    /// A sink sending into the inbox `tx` belongs to.
    pub(crate) fn new(tx: Sender<RouterMsg>) -> Self {
        Self(tx)
    }

    /// The keeper is gone while the server runs: every window open now is told once
    /// ([`KEEPER_LOST_NOTICE`]). Call it once.
    pub fn lost(&self) {
        // A server that is gone no longer cares.
        let _ = self.0.send(RouterMsg::KeeperLost);
    }

    /// The keeper asks this server to hand itself to a newer build's (`HandoffRequested`, ADR-0037): `client` is the
    /// newer client program's path (OS bytes), each window's relaunch, and `channel` this server's end of the
    /// socketpair the new server holds the other end of. The router answers on the channel (see `takeover`).
    pub fn handoff_requested(&self, client: Vec<u8>, channel: OwnedFd) {
        let _ = self.0.send(RouterMsg::Takeover(TakeoverMsg::Requested {
            client,
            channel,
        }));
    }

    /// The keeper handed over `orphan` after [`TerminalKeeper::take_orphans`] returned (its list was not whole): the
    /// router takes it over into the "Recovered" workspace, or lets it go (see `router::restore`). Never blocks.
    pub fn late_orphan(&self, orphan: Orphan) {
        // A server that is gone drops the copies; the keeper still holds the terminal.
        let _ = self.0.send(RouterMsg::LateOrphan(orphan));
    }
}
