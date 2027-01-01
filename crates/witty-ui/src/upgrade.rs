//! Upgrading from the window (ADR-0037): both of an upgrade's window sides, as a model. The window's glue is
//! `app/upgrade.rs`.
//!
//! **The new build's window**, refused by (or connected to) an older server, asks the keeper whether that server
//! can hand its terminals over ([`UpgradePort::servers`], a server with a takeover version): then the banner offers
//! "Upgrade…" in place of "Restart Now…". Confirmed, the upgrade runs on a background thread
//! ([`UpgradePort::take_over`]: the new build's `witty-server --take-over`) while the banner says so. Then the window
//! connects without ever starting a server ([`ServerStart::Never`]): after a takeover, asking for what it was
//! launched for (its launch request, used once; the new server holds a default attach until the old windows are back
//! on their own workspaces); after a failure,
//! as a launch does, learning from the handshake which build serves. When the older server still serves, the banner
//! says the new build could not take over and offers "End Old Terminals…" (a confirmation listing the terminals the
//! keeper holds for it, then Restart Now's stop and start, which asks for the launch request too) and "Keep Old
//! Build" (this window closes). Another upgrade in progress leaves the banner offering "Try Again".
//!
//! **An older server's window** gets `Upgrading`: its open dialog goes unanswered (the new server asks again where it
//! needs an answer), its drags end, its queued launches go, an overlay covers it, nothing it would send goes out but
//! its `Detach`, no command runs and no window opens; frame acks, the refresh rate and pane sizes are held, so nothing
//! the window sends under the overlay is lost, and sent after an abort. `Relaunch` follows: the window asks for an
//! activation token as a launch does and reads the clipboard back, then its link worker replaces the process with the
//! newer client ([`UpgradePort::relaunch`]), carrying the clipboard text it set only while the clipboard still holds it
//! ([`Copied`], [`CarriedText`]; the primary selection is not carried: egui cannot read it back); the overlay stays
//! until the `exec`, or the failure the worker sends back. `UpgradeAborted` instead drops the overlay and leaves a warning: the
//! terminals stay with this build, closing the window ends them (each close confirms with the list), and nothing
//! leaves them unseen (no new window, workspace switch, move or tab dropped outside). A connection that ends under
//! the overlay, or [`UPGRADING_WAIT`] without a word, takes the overlay away too (a relaunch with the worker waits
//! out the bound, whatever the connection does); for [`crate::AWAIT_SERVER`] after that (or after a failed relaunch)
//! a reconnect starts no server: the new one may be about to bind.
//!
//! A relaunched window sets the text it was handed on the clipboard and the primary selection in its first drawn
//! frame, unless the composition root put it on the clipboard before the window opened ([`Handed`]).
//!
//! This module holds the window's upgrade state, both sides ([`UpgradeUi`]); `new_window` holds the new build's
//! window's part of it (the keeper's offer, the upgrade this window ran, and the banner an upgrade puts up), `port`
//! the port and the types it names, `relaunch` the relaunch on its way, and `text` what the banners, the overlay and
//! the questions say.

mod new_window;
mod port;
mod relaunch;
mod text;

use std::cell::Cell;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use witty_protocol::ClientMsg;

use crate::banner::{BannerAction, UpgradeOffer};
use crate::conn::ServerStart;
use crate::raise::Bring;
pub(crate) use new_window::offer_for;
pub use port::{
    CarriedText, Copied, Handed, NoUpgrade, Relaunch, ServerSeen, TakeOver, UpgradePort,
};
#[cfg(test)]
pub(crate) use relaunch::CLIPBOARD_READ_WAIT;
pub(crate) use relaunch::{RelaunchTicket, RelaunchTo, Relaunching, copied};
pub(crate) use text::{
    ABORTED_CLOSE, NO_DETACH, NO_NEW_WINDOW, OVERLAY_TEXT, OVERLAY_TITLE, UPGRADE_QUESTION,
    UPGRADE_SILENT, close_list, end_old_question,
};
#[cfg(test)]
pub(crate) use text::{ABORTED_TAIL, BUSY, UPGRADING, failed_text};

/// How long a window stays under the overlay with no word from its server: past the older server's own bounds
/// from its `Upgrading` to its `Relaunch` (the state part's two waits of 10 s, the windows' relaunch flush of 2 s and
/// the `Released` send's 1 s), with room to spare. When it passes, the window leaves the overlay and serves on. It
/// bounds a relaunch handed to the link worker too, which may wait there on its launch thread behind the launches
/// sent before it (a launch's stat of the binary on a hung mount has no bound); when it passes, the window gives the
/// relaunch up, and the worker never runs it.
pub(crate) const UPGRADING_WAIT: Duration = Duration::from_secs(30);

/// What the starter's run came to, with what the window shows after a failure.
pub(crate) struct Ran {
    outcome: TakeOver,
    /// The terminals the keeper holds for the older server, when the upgrade did not happen.
    held: Vec<String>,
}

impl Ran {
    /// The run's `outcome`, and the terminals the keeper `held` for the older server (none after a takeover).
    pub(crate) fn new(outcome: TakeOver, held: Vec<String>) -> Self {
        Self { outcome, held }
    }

    /// The outcome and the terminals held, for the window to act on.
    pub(crate) fn into_parts(self) -> (TakeOver, Vec<String>) {
        (self.outcome, self.held)
    }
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
    handed: Option<Handed>,
    /// Until this moment a reconnect starts no server: an upgrade this window was part of ended without a word,
    /// and the keeper may be handing the terminals to the new server, which binds the socket only once the older
    /// one let go of it ([`crate::AWAIT_SERVER`]).
    no_start_until: Option<Instant>,
    /// A message that would leave this window's terminals unseen was refused after an aborted upgrade; the next
    /// frame says so (`send` cannot).
    refused: Cell<bool>,
    /// A relaunch's clipboard read was given up unanswered: until this moment (the read's asking plus
    /// [`UPGRADING_WAIT`]) the next paste is its late answer, which egui gives no request id, and reaches no terminal.
    stale_paste_until: Option<Instant>,
}

impl UpgradeUi {
    /// A window that was handed `handed` by the window it replaced (`None`: not relaunched, or nothing carried).
    pub(crate) fn new(handed: Option<Handed>) -> Self {
        Self {
            ask: Ask::Unasked,
            run: Run::Idle,
            old: Old::Serving,
            copied: None,
            handed,
            no_start_until: None,
            refused: Cell::new(false),
            stale_paste_until: None,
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
    /// switch, a tab dropped outside the window, a move to another workspace or a new window, or bringing to the front
    /// what `switches_to` says this window would switch to). Remembered, for [`Self::take_refused`].
    pub(crate) fn refuses(
        &self,
        msg: &ClientMsg,
        shows_workspace: bool,
        switches_to: impl FnOnce(Bring) -> bool,
    ) -> bool {
        if !self.aborted() || !shows_workspace {
            return false;
        }
        let refused = match msg {
            ClientMsg::SwitchWorkspace { .. }
            | ClientMsg::DropTabOutside { .. }
            | ClientMsg::MoveTabToWorkspace { .. }
            | ClientMsg::MoveTerminalToWorkspace { .. }
            | ClientMsg::MoveTabToNewWindow { .. }
            | ClientMsg::MoveTerminalToNewWindow { .. } => true,
            ClientMsg::Reveal { term, .. } => switches_to(Bring::Terminal(*term)),
            ClientMsg::RaiseWorkspace { workspace, .. } => {
                switches_to(Bring::Workspace(*workspace))
            }
            _ => false,
        };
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

    /// A clipboard read given up leaves its late answer to be swallowed until `until`.
    pub(crate) fn expect_stale_paste(&mut self, until: Instant) {
        self.stale_paste_until = Some(until);
    }

    /// Until when the next paste is a given-up read's late answer, if one is expected.
    pub(crate) fn stale_paste_until(&self) -> Option<Instant> {
        self.stale_paste_until
    }

    /// The stale paste came, or its moment passed.
    pub(crate) fn stale_paste_done(&mut self) {
        self.stale_paste_until = None;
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
    pub(crate) fn take_handed(&mut self) -> Option<Handed> {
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
