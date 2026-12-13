//! Upgrading from the window (ADR-0037): both of an upgrade's window sides, as a model. The window's glue is
//! `app/upgrade.rs`.
//!
//! **The new build's window**, refused by (or connected to) an older server, asks the keeper whether that server
//! can hand its terminals over ([`UpgradePort::servers`], a server with a takeover version): then the banner offers
//! "Upgrade…" in place of "Restart Now…". Confirmed, the upgrade runs on a background thread
//! ([`UpgradePort::take_over`]: the new build's `jetty-server --take-over`) while the banner says so. Then the window
//! connects without ever starting a server ([`ServerStart::Never`]): after a takeover, on the Overview (the old
//! windows come back on their own workspaces, which a default attach could take from them first); after a failure,
//! as a launch does, learning from the handshake which build serves. When the older server still serves, the banner
//! says the new build could not take over and offers "End Old Terminals…" (a confirmation listing the terminals the
//! keeper holds for it, then Restart Now's stop and start) and "Keep Old Build" (this window closes). Another
//! upgrade in progress leaves the banner offering "Try Again".
//!
//! **An older server's window** gets `Upgrading`: its open dialog goes unanswered (the new server asks again where it
//! needs an answer), its drags end, its queued launches go, an overlay covers it, nothing it would send goes out but
//! its `Detach`, no command runs and no window opens; frame acks, the refresh rate and pane sizes are held, so nothing
//! the window sends under the overlay is lost, and sent after an abort. `Relaunch` follows: the window asks for an
//! activation token as a launch does and reads the clipboard back, then its link worker replaces the process with the
//! newer client ([`UpgradePort::relaunch`]), carrying the clipboard text it set only while the clipboard still holds it
//! ([`CarriedText`]; the primary selection is not carried: egui cannot read it back); the overlay stays until the
//! `exec`, or the failure the worker sends back. `UpgradeAborted` instead drops the overlay and leaves a warning: the
//! terminals stay with this build, closing the window ends them (each close confirms with the list), and nothing
//! leaves them unseen (no new window, workspace switch, move or tab dropped outside). A connection that ends under
//! the overlay, or [`UPGRADING_WAIT`] without a word, takes the overlay away too (a relaunch with the worker waits
//! out the bound, whatever the connection does); for [`crate::AWAIT_SERVER`] after that (or after a failed relaunch)
//! a reconnect starts no server: the new one may be about to bind.
//!
//! A relaunched window sets the text it was handed on the clipboard and the primary selection in its first drawn
//! frame.
//!
//! This module holds the window's upgrade state, both sides ([`UpgradeUi`]); `port` holds the port and the types it
//! names, `relaunch` the relaunch on its way, and `text` what the banners, the overlay and the questions say.

mod port;
mod relaunch;
mod text;

use std::cell::Cell;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, TryRecvError};
use jetty_protocol::ClientMsg;

use crate::banner::{BannerAction, UpgradeOffer};
use crate::conn::ServerStart;
pub use port::{CarriedText, NoUpgrade, Relaunch, ServerSeen, TakeOver, UpgradePort};
pub(crate) use relaunch::{RelaunchTicket, RelaunchTo, Relaunching, carried};
pub(crate) use text::{
    ABORTED_CLOSE, NO_DETACH, NO_NEW_WINDOW, OVERLAY_TEXT, OVERLAY_TITLE, UPGRADE_QUESTION,
    UPGRADE_SILENT, close_list, end_old_question,
};
#[cfg(test)]
pub(crate) use text::{ABORTED_TAIL, BUSY, UPGRADING, failed_text};

/// How long a window stays under the overlay with no word from its server: past the older server's own bounds
/// from its `Upgrading` to its `Relaunch` (the state part's two waits of 10 s, the windows' relaunch flush of 2 s and
/// the `Released` send's 1 s), with room to spare. When it passes, the window leaves the overlay and serves on. It
/// bounds a relaunch handed to the link worker too, which may wait there behind file checks and desktop calls (a
/// file check on a hung mount has no bound); when it passes, the window gives the relaunch up, and the worker never
/// runs it.
pub(crate) const UPGRADING_WAIT: Duration = Duration::from_secs(30);

/// What the starter's run came to, with what the window shows after a failure.
pub(crate) struct Ran {
    pub(crate) outcome: TakeOver,
    /// The terminals the keeper holds for the older server, when the upgrade did not happen.
    pub(crate) held: Vec<String>,
}

/// What an upgrade does to the banner.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UpgradeBanner {
    /// Nothing: the connection's banner shows.
    Connection,
    /// No banner: the overlay speaks for the window.
    Hidden,
    /// This banner, in place of the connection's.
    Shows(String, BannerAction),
}

/// The older server's offer: asked of the keeper once per connection.
enum Ask {
    /// Not asked yet.
    Unasked,
    /// The keeper is being asked.
    Asking(Receiver<UpgradeOffer>),
    /// The answer.
    Known(UpgradeOffer),
}

/// The upgrade this window ran, as the new build's window.
enum Run {
    /// None.
    Idle,
    /// The starter runs.
    Running(Receiver<Ran>),
    /// Another upgrade was in progress.
    Busy,
    /// It did not happen: why, and the older server's terminals.
    Failed { line: String, held: Vec<String> },
}

/// This window as an older server's window.
enum Old {
    /// No upgrade.
    Serving,
    /// `Upgrading` since this moment: the overlay is up and nothing is sent.
    Upgrading(Instant),
    /// `Relaunch`: waiting for the token and the clipboard's answer, then for the link worker.
    Relaunching(Relaunching),
    /// The relaunch went to the link worker at this moment: its `exec` ends the window, or its failure comes back.
    RelaunchSent(Instant, RelaunchTicket),
    /// `UpgradeAborted`: the server's text, for the warning.
    Aborted(String),
}

/// The window's upgrade state, both sides, and the text it carries.
pub(crate) struct UpgradeUi {
    ask: Ask,
    run: Run,
    old: Old,
    /// What this window last put on the clipboard (the primary selection is not carried: egui cannot read it back
    /// to tell whether this window still owns it).
    copied: Option<String>,
    /// Text handed over by the window this one replaced, set in the first drawn frame.
    handed: Option<CarriedText>,
    /// Until this moment a reconnect starts no server: an upgrade this window was part of ended without a word,
    /// and the keeper may be handing the terminals to the new server, which binds the socket only once the older
    /// one let go of it ([`crate::AWAIT_SERVER`]).
    no_start_until: Option<Instant>,
    /// A message that would leave this window's terminals unseen was refused after an aborted upgrade; the next
    /// frame says so (`send` cannot).
    refused: Cell<bool>,
}

impl UpgradeUi {
    /// A window that was handed `handed` by the window it replaced (`None`: not relaunched, or nothing carried).
    pub(crate) fn new(handed: Option<CarriedText>) -> Self {
        Self {
            ask: Ask::Unasked,
            run: Run::Idle,
            old: Old::Serving,
            copied: None,
            handed,
            no_start_until: None,
            refused: Cell::new(false),
        }
    }

    /// Whether the window sends nothing but its `Detach`: from `Upgrading` until it is relaunched or the upgrade
    /// aborted.
    pub(crate) fn holds_input(&self) -> bool {
        matches!(
            self.old,
            Old::Upgrading(_) | Old::Relaunching(_) | Old::RelaunchSent(..)
        )
    }

    /// Whether `msg` is held back after an aborted upgrade, from a window showing a workspace: it would leave this
    /// window's terminals in a workspace no window shows, which no window of the new build can open (a workspace
    /// switch, a tab dropped outside the window, a move to another workspace or a new window). Remembered, for
    /// [`Self::take_refused`].
    pub(crate) fn refuses(&self, msg: &ClientMsg, shows_workspace: bool) -> bool {
        let detaches = matches!(
            msg,
            ClientMsg::SwitchWorkspace { .. }
                | ClientMsg::DropTabOutside { .. }
                | ClientMsg::MoveTabToWorkspace { .. }
                | ClientMsg::MoveTerminalToWorkspace { .. }
                | ClientMsg::MoveTabToNewWindow { .. }
        );
        let refused = self.aborted() && shows_workspace && detaches;
        if refused {
            self.refused.set(true);
        }
        refused
    }

    /// Whether a message was refused since the last call.
    pub(crate) fn take_refused(&self) -> bool {
        self.refused.replace(false)
    }

    /// Whether a reconnect at `now` may start a server.
    pub(crate) fn reconnect_start(&self, now: Instant) -> ServerStart {
        if self.no_start_until.is_some_and(|until| now < until) {
            ServerStart::Never
        } else {
            ServerStart::IfNoneAnswers
        }
    }

    /// No reconnect starts a server for [`crate::AWAIT_SERVER`] from `now`.
    pub(crate) fn hold_server_start(&mut self, now: Instant) {
        self.no_start_until = Some(now + crate::AWAIT_SERVER);
    }

    /// Whether an upgrade away from this window's server aborted: its closes end terminals and no window opens.
    pub(crate) fn aborted(&self) -> bool {
        matches!(self.old, Old::Aborted(_))
    }

    /// A new connection: its server is asked about afresh.
    pub(crate) fn reconnected(&mut self) {
        self.ask = Ask::Unasked;
    }

    // The new build's window.

    /// Whether the keeper is still to be asked about this connection's server.
    pub(crate) fn unasked(&self) -> bool {
        matches!(self.ask, Ask::Unasked)
    }

    /// The keeper is being asked; its answer comes on `rx`.
    pub(crate) fn asking(&mut self, rx: Receiver<UpgradeOffer>) {
        self.ask = Ask::Asking(rx);
    }

    /// What the banner offers for the older server is `offer`, without asking the keeper.
    pub(crate) fn offer_known(&mut self, offer: UpgradeOffer) {
        self.ask = Ask::Known(offer);
    }

    /// Takes up the keeper's answer, if it came; a thread that ended without one leaves "Restart Now…".
    pub(crate) fn poll_offer(&mut self) {
        if let Ask::Asking(rx) = &self.ask {
            match rx.try_recv() {
                Ok(offer) => self.ask = Ask::Known(offer),
                Err(TryRecvError::Disconnected) => self.ask = Ask::Known(UpgradeOffer::RestartNow),
                Err(TryRecvError::Empty) => {}
            }
        }
    }

    /// What the banner offers for an older server.
    pub(crate) fn offer(&self) -> UpgradeOffer {
        match &self.ask {
            Ask::Known(offer) => *offer,
            Ask::Unasked | Ask::Asking(_) => UpgradeOffer::Asking,
        }
    }

    /// The upgrade this window ran is running; its end comes on `rx`.
    pub(crate) fn running(&mut self, rx: Receiver<Ran>) {
        self.run = Run::Running(rx);
    }

    /// The upgrade this window ran did not happen, for the reason `line`; the keeper holds `held` for the older
    /// server.
    pub(crate) fn run_failed(&mut self, line: String, held: Vec<String>) {
        self.run = Run::Failed { line, held };
    }

    /// Another upgrade was in progress.
    pub(crate) fn run_busy(&mut self) {
        self.run = Run::Busy;
    }

    /// Forgets the upgrade this window ran.
    pub(crate) fn forget_run(&mut self) {
        self.run = Run::Idle;
    }

    /// Whether the upgrade this window ran did not happen.
    pub(crate) fn failed(&self) -> bool {
        matches!(self.run, Run::Failed { .. })
    }

    /// The end of the upgrade this window ran, once it came; a thread that ended without one is a failure.
    pub(crate) fn poll_run(&mut self) -> Option<Ran> {
        let Run::Running(rx) = &self.run else {
            return None;
        };
        match rx.try_recv() {
            Ok(ran) => Some(ran),
            Err(TryRecvError::Disconnected) => Some(Ran {
                outcome: TakeOver::Failed("the upgrade's thread ended".to_owned()),
                held: Vec::new(),
            }),
            Err(TryRecvError::Empty) => None,
        }
    }

    /// The terminals the keeper holds for the older server, after an upgrade this window ran failed.
    pub(crate) fn held(&self) -> &[String] {
        match &self.run {
            Run::Failed { held, .. } => held.as_slice(),
            Run::Idle | Run::Running(_) | Run::Busy => &[],
        }
    }

    /// The banner an upgrade puts up in place of the connection's, for a window whose connection is `ready` (welcomed) and
    /// reached an `older` server.
    pub(crate) fn banner(&self, ready: bool, older: bool) -> UpgradeBanner {
        match &self.old {
            Old::Upgrading(_) | Old::Relaunching(_) | Old::RelaunchSent(..) => {
                return UpgradeBanner::Hidden;
            }
            Old::Aborted(text) if ready => {
                return UpgradeBanner::Shows(
                    format!("{} {}", text.trim_end(), text::ABORTED_TAIL),
                    BannerAction::None,
                );
            }
            Old::Aborted(_) | Old::Serving => {}
        }
        let closes_window = !ready;
        match &self.run {
            Run::Running(_) => UpgradeBanner::Shows(text::UPGRADING.to_owned(), BannerAction::None),
            Run::Busy if older => UpgradeBanner::Shows(
                text::BUSY.to_owned(),
                BannerAction::TryAgainOrLater { closes_window },
            ),
            Run::Failed { line, .. } if older => {
                UpgradeBanner::Shows(text::failed_text(line), BannerAction::EndOldOrKeep)
            }
            Run::Idle | Run::Busy | Run::Failed { .. } => UpgradeBanner::Connection,
        }
    }

    // An older server's window.

    /// `Upgrading` from `now`: the overlay is up.
    pub(crate) fn upgrading(&mut self, now: Instant) {
        self.old = Old::Upgrading(now);
    }

    /// Since when the overlay is up, while it is (and no relaunch waits).
    pub(crate) fn upgrading_since(&self) -> Option<Instant> {
        match self.old {
            Old::Upgrading(since) => Some(since),
            Old::Serving | Old::Relaunching(_) | Old::RelaunchSent(..) | Old::Aborted(_) => None,
        }
    }

    /// The relaunch goes to the link worker at `now`, with the returned ticket: the overlay stays until its `exec` or
    /// its failure.
    pub(crate) fn relaunch_sent(&mut self, now: Instant) -> RelaunchTicket {
        let ticket = RelaunchTicket::default();
        self.old = Old::RelaunchSent(now, ticket.clone());
        ticket
    }

    /// When the relaunch went to the link worker, while it is in flight.
    pub(crate) fn relaunch_sent_at(&self) -> Option<Instant> {
        match &self.old {
            Old::RelaunchSent(at, _) => Some(*at),
            Old::Serving | Old::Upgrading(_) | Old::Relaunching(_) | Old::Aborted(_) => None,
        }
    }

    /// Whether `ticket`'s relaunch is the one in flight.
    pub(crate) fn relaunch_in_flight(&self, ticket: &RelaunchTicket) -> bool {
        matches!(&self.old, Old::RelaunchSent(_, t) if t == ticket)
    }

    /// Gives up on the relaunch in flight: the worker never runs it. The window serves on ([`Self::serve`]).
    pub(crate) fn give_up_relaunch(&mut self) {
        if let Old::RelaunchSent(_, ticket) = &self.old {
            ticket.cancel();
        }
        self.serve();
    }

    /// The overlay goes and the window serves on (an upgrade gone silent, or a relaunch that failed).
    pub(crate) fn serve(&mut self) {
        self.old = Old::Serving;
    }

    /// `Relaunch`: `relaunch` waits for its token and the clipboard.
    pub(crate) fn relaunching(&mut self, relaunch: Relaunching) {
        self.old = Old::Relaunching(relaunch);
    }

    /// `UpgradeAborted`, with the server's `text`.
    pub(crate) fn abort(&mut self, text: String) {
        self.old = Old::Aborted(text);
    }

    /// The relaunch waiting for its token, taken out (the window serves meanwhile; put it back with
    /// [`Self::relaunching`] to go on waiting).
    pub(crate) fn take_relaunch(&mut self) -> Option<Relaunching> {
        match std::mem::replace(&mut self.old, Old::Serving) {
            Old::Relaunching(wait) => Some(wait),
            other => {
                self.old = other;
                None
            }
        }
    }

    // The text carried across a relaunch.

    /// Remembers `text` as what this window last put on the clipboard, to carry across a relaunch while it still
    /// owns it.
    pub(crate) fn remember(&mut self, text: &str) {
        self.copied = Some(text.to_owned());
    }

    /// What this window last put on the clipboard.
    pub(crate) fn copied(&self) -> Option<&str> {
        self.copied.as_deref()
    }

    /// What the replaced window handed over, once.
    pub(crate) fn take_handed(&mut self) -> Option<CarriedText> {
        self.handed.take()
    }

    /// Waits up to `timeout` for the keeper's answer or the end of the upgrade this window ran, if one is still to
    /// come; whether it came (or none was to come).
    #[cfg(test)]
    pub(crate) fn await_thread(&self, timeout: Duration) -> bool {
        let mut ready = crossbeam_channel::Select::new();
        match (&self.ask, &self.run) {
            (Ask::Asking(rx), _) => {
                ready.recv(rx);
            }
            (_, Run::Running(rx)) => {
                ready.recv(rx);
            }
            _ => return true,
        }
        ready.ready_timeout(timeout).is_ok()
    }
}

/// What the banner offers for the older server `pid`, given the keeper's `servers`: "Upgrade…" when the keeper
/// parents it and it speaks a handoff version (ADR-0037), else "Restart Now…".
pub(crate) fn offer_for(pid: u32, servers: &[ServerSeen]) -> UpgradeOffer {
    if servers.iter().any(|s| s.pid == pid && s.takeover_proto > 0) {
        UpgradeOffer::Upgrade
    } else {
        UpgradeOffer::RestartNow
    }
}
