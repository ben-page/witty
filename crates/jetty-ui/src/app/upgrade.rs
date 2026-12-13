//! Upgrading from the window (ADR-0037): both of an upgrade's window sides.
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
//! activation token as a launch does and reads the clipboard back, then replaces itself with the newer client
//! ([`UpgradePort::relaunch`]), carrying the clipboard text it set only while the clipboard still holds it
//! ([`CarriedText`]; the primary selection is not carried: egui cannot read it back). `UpgradeAborted` instead drops
//! the overlay and leaves a warning: the terminals stay with this build, closing the window ends them (each close
//! confirms with the list), and nothing leaves them unseen (no new window, workspace switch, move or tab dropped
//! outside). A link that ends under the overlay, or `UPGRADING_WAIT` without a word, takes the overlay away too; for
//! `AWAIT_SERVER` after that (or after a failed relaunch) a reconnect starts no server: the new one may be about to
//! bind.
//!
//! A relaunched window sets the text it was handed on the clipboard and the primary selection in its first drawn
//! frame.
//!
//! This module holds the port, the types it names and the state of both sides; `new_window` and `old_window` hold
//! each side's steps, and `tests` (in tests only) runs them through the window.

mod new_window;
mod old_window;

use std::cell::Cell;
use std::io;
use std::path::PathBuf;
use std::time::Instant;

use crossbeam_channel::Receiver;
use jetty_platform::ActivationToken;
use jetty_protocol::ClientMsg;

use super::ClientApp;
use crate::banner::UpgradeOffer;
use crate::conn::ServerStart;
use crate::selection::CopyTarget;
use new_window::Ran;
pub(super) use new_window::UpgradeBanner;
pub(super) use old_window::NO_NEW_WINDOW;
use old_window::Relaunching;

/// One server the keeper parents, as its `ListServers` answer names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServerSeen {
    /// The server's pid.
    pub pid: u32,
    /// The handoff protocol version it speaks; 0: it cannot hand its terminals over.
    pub takeover_proto: u32,
}

/// How an upgrade this window ran ended: the starter's exit and its one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TakeOver {
    /// The new build's server took over (exit 0).
    Done(String),
    /// Another upgrade is in progress (exit 75): try again after it.
    Busy(String),
    /// It did not happen, and why (any other exit, or the starter could not run). A server may serve all the same:
    /// the older one, or this build's, started plain when there was nothing to take over.
    Failed(String),
}

/// A window replacing itself with the newer build's client (ADR-0037).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relaunch {
    /// The newer client, as the older server named it.
    pub exe: PathBuf,
    /// The arguments the older server chose (what the window shows again).
    pub args: Vec<String>,
    /// The windowing system's activation token for the new window, if one arrived in time.
    pub activation_token: Option<ActivationToken>,
    /// The clipboard and primary-selection text this window set last.
    pub carried: CarriedText,
}

/// The keeper, the starter and the `exec`, as the window reaches them for an upgrade; the composition root builds
/// it (`apps/client`). Every method but [`Self::relaunch`] blocks: the window calls them on a background thread.
pub trait UpgradePort: Send + Sync {
    /// The servers the keeper parents; empty when no keeper answers (it is not started for this).
    fn servers(&self) -> Vec<ServerSeen>;
    /// Runs an upgrade to this build (its `jetty-server --take-over`) and waits for its end.
    fn take_over(&self) -> TakeOver;
    /// The command lines of the terminals the keeper holds for server `pid`; empty when it holds none or does not
    /// answer.
    fn held_terminals(&self, pid: u32) -> Vec<String>;
    /// Replaces this process with `relaunch`'s client; returns only when that failed, with why. On the UI thread:
    /// the window has nothing left to do.
    fn relaunch(&self, relaunch: Relaunch) -> io::Error;
}

/// The port where upgrades are not supported (another platform): no server can hand over, so the banner keeps
/// "Restart Now…".
pub struct NoUpgrade;

impl UpgradePort for NoUpgrade {
    fn servers(&self) -> Vec<ServerSeen> {
        Vec::new()
    }

    fn take_over(&self) -> TakeOver {
        TakeOver::Failed("upgrades are not supported here".to_owned())
    }

    fn held_terminals(&self, _pid: u32) -> Vec<String> {
        Vec::new()
    }

    fn relaunch(&self, _relaunch: Relaunch) -> io::Error {
        io::Error::new(io::ErrorKind::Unsupported, "relaunch is not supported here")
    }
}

/// The text a window carries across its relaunch: its clipboard and primary selection (ADR-0037, at most
/// [`Self::MAX_TEXT`] each, else not carried). The relaunching window writes it to the memory file the new client
/// inherits ([`Self::to_bytes`]); the new client reads it back ([`Self::from_bytes`]). The format is one version
/// byte, then each text as a little-endian `u32` length (0: none) and its UTF-8 bytes: an older build writes it and
/// every later one reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CarriedText {
    /// What the window last put on the clipboard.
    pub clipboard: Option<String>,
    /// What the window last offered as the primary selection.
    pub primary: Option<String>,
}

impl CarriedText {
    /// The most bytes of each text carried; a longer one is not carried.
    pub const MAX_TEXT: usize = 1 << 20;
    /// The most bytes the file can hold.
    pub const MAX_BYTES: usize = 1 + 2 * (4 + Self::MAX_TEXT);
    /// The format's version byte.
    const VERSION: u8 = 1;

    /// Whether there is nothing to carry.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.clipboard.is_none() && self.primary.is_none()
    }

    /// The file's bytes; a text over [`Self::MAX_TEXT`] is left out.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![Self::VERSION];
        for text in [&self.clipboard, &self.primary] {
            let text = text
                .as_deref()
                .filter(|t| t.len() <= Self::MAX_TEXT)
                .unwrap_or("");
            let len = u32::try_from(text.len()).unwrap_or(0);
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(text.as_bytes());
        }
        out
    }

    /// The texts in `bytes`; `None` for another version or a malformed file. An empty or non-UTF-8 text is none.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (&version, mut rest) = bytes.split_first()?;
        if version != Self::VERSION {
            return None;
        }
        let mut next = || -> Option<Option<String>> {
            let (len, after) = rest.split_first_chunk::<4>()?;
            let len = usize::try_from(u32::from_le_bytes(*len)).ok()?;
            if len > Self::MAX_TEXT || len > after.len() {
                return None;
            }
            let (text, after) = after.split_at(len);
            rest = after;
            Some(
                String::from_utf8(text.to_vec())
                    .ok()
                    .filter(|t| !t.is_empty()),
            )
        };
        let clipboard = next()?;
        let primary = next()?;
        Some(Self { clipboard, primary })
    }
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
    /// `Relaunch`: waiting for the token and the clipboard's answer, then the `exec`.
    Relaunching(Relaunching),
    /// `UpgradeAborted`: the server's text, for the warning.
    Aborted(String),
}

/// The window's upgrade state, both sides, and the text it carries.
pub(super) struct UpgradeUi {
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
    pub(super) fn new(handed: Option<CarriedText>) -> Self {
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
    pub(super) fn holds_input(&self) -> bool {
        matches!(self.old, Old::Upgrading(_) | Old::Relaunching(_))
    }

    /// Whether `msg` is held back after an aborted upgrade, from a window showing a workspace: it would leave this
    /// window's terminals in a workspace no window shows, which no window of the new build can open (a workspace
    /// switch, a tab dropped outside the window, a move to another workspace or a new window). Remembered, for
    /// [`Self::take_refused`].
    pub(super) fn refuses(&self, msg: &ClientMsg, shows_workspace: bool) -> bool {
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
    fn take_refused(&self) -> bool {
        self.refused.replace(false)
    }

    /// Whether a reconnect at `now` may start a server.
    pub(super) fn reconnect_start(&self, now: Instant) -> ServerStart {
        if self.no_start_until.is_some_and(|until| now < until) {
            ServerStart::Never
        } else {
            ServerStart::IfNoneAnswers
        }
    }

    /// No reconnect starts a server for [`crate::AWAIT_SERVER`] from `now`.
    fn hold_server_start(&mut self, now: Instant) {
        self.no_start_until = Some(now + crate::AWAIT_SERVER);
    }

    /// Whether an upgrade away from this window's server aborted: its closes end terminals and no window opens.
    pub(super) fn aborted(&self) -> bool {
        matches!(self.old, Old::Aborted(_))
    }

    /// A new connection: its server is asked about afresh.
    pub(super) fn reconnected(&mut self) {
        self.ask = Ask::Unasked;
    }

    /// The older server's window is now `old`.
    fn set_old(&mut self, old: Old) {
        self.old = old;
    }

    /// The keeper's answer about the older server is now `ask`.
    fn set_ask(&mut self, ask: Ask) {
        self.ask = ask;
    }

    /// The upgrade this window ran is now `run`.
    fn set_run(&mut self, run: Run) {
        self.run = run;
    }

    /// The relaunch waiting for its token, taken out (the window serves meanwhile; put it back to go on waiting).
    fn take_relaunch(&mut self) -> Option<Relaunching> {
        match std::mem::replace(&mut self.old, Old::Serving) {
            Old::Relaunching(wait) => Some(wait),
            other => {
                self.old = other;
                None
            }
        }
    }

    /// Remembers `text` as what this window last put on the clipboard, to carry across a relaunch while it still
    /// owns it.
    fn remember(&mut self, text: &str) {
        self.copied = Some(text.to_owned());
    }

    /// What the replaced window handed over, once.
    fn take_handed(&mut self) -> Option<CarriedText> {
        self.handed.take()
    }
}

impl ClientApp {
    /// Puts `text` on the clipboard (remembering it, to carry across a relaunch) or offers it as the primary
    /// selection.
    pub(in crate::app) fn set_clipboard(&mut self, target: CopyTarget, text: String) {
        match target {
            CopyTarget::Clipboard => {
                self.upgrade.remember(&text);
                self.ctx.copy_text(text);
            }
            CopyTarget::Primary => {
                self.ctx
                    .send_cmd(egui::OutputCommand::TextSelectionSettled(text));
            }
        }
    }

    /// From the first drawn frame: sets what the replaced window handed over.
    pub(in crate::app) fn set_handed_text(&mut self) {
        let Some(handed) = self.upgrade.take_handed() else {
            return;
        };
        if let Some(text) = handed.clipboard {
            self.set_clipboard(CopyTarget::Clipboard, text);
        }
        if let Some(text) = handed.primary {
            self.set_clipboard(CopyTarget::Primary, text);
        }
    }
}

#[cfg(test)]
mod tests;
