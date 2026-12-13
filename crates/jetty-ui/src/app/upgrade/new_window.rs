//! An upgrade as the new build's window sees it: what the banner offers an older server (the keeper's answer),
//! the run on a background thread, and its outcomes: a takeover (connect on the Overview), another upgrade in
//! progress (Try Again), or a failure (connect as a launch does; while the older server serves, decision 6's
//! End Old Terminals… and Keep Old Build). No connect after an upgrade starts a server.

use std::thread;

use crossbeam_channel::{TryRecvError, bounded};
use jetty_protocol::AttachTo;

use super::super::banner::link_status;
use super::super::{ClientApp, Confirmed, Dialog};
use super::old_window::ABORTED_TAIL;
use super::{Ask, Old, Run, ServerSeen, TakeOver};
use crate::banner::{BannerAction, UpgradeOffer, older_server};
use crate::conn::{ConnState, Connection, ServerStart};

/// What the starter's run came to, with what the window shows after a failure.
pub(super) struct Ran {
    pub(super) outcome: TakeOver,
    /// The terminals the keeper holds for the older server, when the upgrade did not happen.
    pub(super) held: Vec<String>,
}

/// The banner while this window's upgrade runs.
pub(super) const UPGRADING: &str =
    "Upgrading Jetty to this version: the running server hands its terminals over…";
/// The banner after another upgrade was in progress.
pub(super) const BUSY: &str =
    "Another window is upgrading Jetty now. Try again once it has finished.";

/// How the new server's own report of a failed takeover begins (its `TakeOverResult` text, which the starter
/// prints): the banner says it once.
const NEW_SERVER_SAID: &str = "The new build's server did not take over: ";

/// The banner when the new build could not take over (`line`: the starter's) and the older server still serves.
pub(super) fn failed_text(line: &str) -> String {
    let why = line.strip_prefix(NEW_SERVER_SAID).unwrap_or(line);
    format!(
        "The new build couldn't take over: {}. The old build keeps running its terminals.",
        why.trim_end_matches('.')
    )
}

/// The question "End Old Terminals…" asks, listing `held`.
fn end_old_question(held: &[String]) -> String {
    let mut q = "End every terminal of the old build and start this version's server?".to_owned();
    if held.is_empty() {
        return q;
    }
    q.push_str(" This ends:\n");
    for command in held {
        q.push_str("  ");
        q.push_str(command);
        q.push('\n');
    }
    q
}

/// The question "Upgrade…" asks.
const UPGRADE_QUESTION: &str = "Upgrade the running Jetty to this version? Every terminal \
     keeps running, and every open window reopens as this version.";

/// What an upgrade does to the banner.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::app) enum UpgradeBanner {
    /// Nothing: the link's banner shows.
    Link,
    /// No banner: the overlay speaks for the window.
    Hidden,
    /// This banner, in place of the link's.
    Shows(String, BannerAction),
}

impl ClientApp {
    /// From `logic`: asks the keeper about an older server this window reached, once per connection, and takes up
    /// the keeper's answer and the end of an upgrade this window ran.
    pub(in crate::app) fn poll_upgrade(&mut self) {
        self.leave_silent_upgrade(std::time::Instant::now());
        self.say_refused();
        self.ask_about_older_server();
        if let Ask::Asking(rx) = &self.upgrade.ask {
            match rx.try_recv() {
                Ok(offer) => self.upgrade.set_ask(Ask::Known(offer)),
                Err(TryRecvError::Disconnected) => {
                    self.upgrade.set_ask(Ask::Known(UpgradeOffer::RestartNow));
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Run::Running(rx) = &self.upgrade.run {
            match rx.try_recv() {
                Ok(ran) => self.upgrade_ran(ran),
                Err(TryRecvError::Disconnected) => self.upgrade_ran(Ran {
                    outcome: TakeOver::Failed("the upgrade's thread ended".to_owned()),
                    held: Vec::new(),
                }),
                Err(TryRecvError::Empty) => {}
            }
        }
        // A server of this build welcomed the window after all (there was nothing to take over, so the new one
        // started plain): no failure to show.
        if matches!(self.upgrade.run, Run::Failed { .. })
            && self.conn_state() == Some(ConnState::Ready)
            && !self.reached_older_server()
        {
            self.upgrade.set_run(Run::Idle);
        }
    }

    /// Whether this window's link is to an older server: refused by it, or welcomed at an older protocol.
    fn reached_older_server(&self) -> bool {
        let negotiated = self.link.conn().and_then(Connection::proto);
        older_server(&link_status(&self.link), negotiated)
    }

    /// Starts asking the keeper whether the older server this window reached can hand over.
    fn ask_about_older_server(&mut self) {
        if !matches!(self.upgrade.ask, Ask::Unasked) || !self.reached_older_server() {
            return;
        }
        let Some(pid) = self.link.conn().and_then(Connection::server_pid) else {
            // Not identified: it cannot be matched to the keeper's list.
            self.upgrade.set_ask(Ask::Known(UpgradeOffer::RestartNow));
            return;
        };
        let (tx, rx) = bounded(1);
        let port = std::sync::Arc::clone(&self.upgrader);
        let ctx = self.ctx.clone();
        let spawned = thread::Builder::new()
            .name("jetty-upgrade-ask".into())
            .spawn(move || {
                let _ = tx.send(offer_for(pid, &port.servers()));
                ctx.request_repaint();
            });
        self.upgrade.set_ask(match spawned {
            Ok(_) => Ask::Asking(rx),
            Err(e) => {
                tracing::warn!(error = %e, "could not ask the keeper about the server");
                Ask::Known(UpgradeOffer::RestartNow)
            }
        });
    }

    /// What the banner offers for an older server.
    pub(in crate::app) fn upgrade_offer(&self) -> UpgradeOffer {
        match &self.upgrade.ask {
            Ask::Known(offer) => *offer,
            Ask::Unasked | Ask::Asking(_) => UpgradeOffer::Asking,
        }
    }

    /// The banner's "Upgrade…": asks first.
    pub(in crate::app) fn ask_upgrade(&mut self) {
        self.open_dialog(Dialog::Confirm {
            text: UPGRADE_QUESTION.to_owned(),
            ok: "Upgrade",
            then: Confirmed::Upgrade,
        });
    }

    /// Runs the upgrade on a background thread; the banner says so until it ends.
    pub(in crate::app) fn start_upgrade(&mut self) {
        let old = self.link.conn().and_then(Connection::server_pid);
        let (tx, rx) = bounded(1);
        let port = std::sync::Arc::clone(&self.upgrader);
        let ctx = self.ctx.clone();
        let spawned = thread::Builder::new()
            .name("jetty-upgrade".into())
            .spawn(move || {
                let outcome = port.take_over();
                let held = match (&outcome, old) {
                    (TakeOver::Done(_), _) | (_, None) => Vec::new(),
                    (_, Some(pid)) => port.held_terminals(pid),
                };
                let _ = tx.send(Ran { outcome, held });
                ctx.request_repaint();
            });
        self.upgrade.set_run(match spawned {
            Ok(_) => Run::Running(rx),
            Err(e) => Run::Failed {
                line: format!("could not start the upgrade: {e}"),
                held: Vec::new(),
            },
        });
    }

    /// The upgrade ended: after a takeover the window connects on the Overview; after a failure it connects as a
    /// launch does; neither starts a server. Another upgrade in progress leaves the link as it is.
    fn upgrade_ran(&mut self, ran: Ran) {
        tracing::info!(outcome = ?ran.outcome, "the upgrade ended");
        match ran.outcome {
            TakeOver::Done(_) => {
                self.upgrade.set_run(Run::Idle);
                self.reconnect_to(&AttachTo::Overview, ServerStart::Never);
            }
            TakeOver::Busy(_) => self.upgrade.set_run(Run::Busy),
            TakeOver::Failed(line) => {
                self.upgrade.set_run(Run::Failed {
                    line,
                    held: ran.held,
                });
                self.reconnect_to(&AttachTo::Default, ServerStart::Never);
            }
        }
    }

    /// The banner's "Try Again" after another upgrade was in progress: connects again (never starting a server);
    /// the server that answers says what the banner offers.
    pub(in crate::app) fn try_upgrade_again(&mut self) {
        self.upgrade.set_run(Run::Idle);
        self.reconnect_to(&AttachTo::Default, ServerStart::Never);
    }

    /// The banner's "End Old Terminals…": asks, listing what the keeper holds for the older server.
    pub(in crate::app) fn ask_end_old_terminals(&mut self) {
        let held = match &self.upgrade.run {
            Run::Failed { held, .. } => held.as_slice(),
            Run::Idle | Run::Running(_) | Run::Busy => &[],
        };
        let text = end_old_question(held);
        self.open_dialog(Dialog::Confirm {
            text,
            ok: "End Old Terminals",
            then: Confirmed::RestartServer,
        });
    }

    /// Forgets the upgrade this window ran (Restart Now, End Old Terminals: the older server is stopped).
    pub(in crate::app) fn forget_upgrade_run(&mut self) {
        self.upgrade.set_run(Run::Idle);
    }

    /// The banner an upgrade puts up in place of the link's, if any.
    pub(in crate::app) fn upgrade_banner(&self) -> UpgradeBanner {
        match &self.upgrade.old {
            Old::Upgrading(_) | Old::Relaunching(_) => return UpgradeBanner::Hidden,
            Old::Aborted(text) if self.conn_state() == Some(ConnState::Ready) => {
                return UpgradeBanner::Shows(
                    format!("{} {ABORTED_TAIL}", text.trim_end()),
                    BannerAction::None,
                );
            }
            Old::Aborted(_) | Old::Serving => {}
        }
        let older = self.reached_older_server();
        let closes_window = !matches!(self.conn_state(), Some(ConnState::Ready));
        match &self.upgrade.run {
            Run::Running(_) => UpgradeBanner::Shows(UPGRADING.to_owned(), BannerAction::None),
            Run::Busy if older => UpgradeBanner::Shows(
                BUSY.to_owned(),
                BannerAction::TryAgainOrLater { closes_window },
            ),
            Run::Failed { line, .. } if older => {
                UpgradeBanner::Shows(failed_text(line), BannerAction::EndOldOrKeep)
            }
            Run::Idle | Run::Busy | Run::Failed { .. } => UpgradeBanner::Link,
        }
    }
}

/// What the banner offers for the older server `pid`, given the keeper's `servers`: "Upgrade…" when the keeper
/// parents it and it speaks a handoff version (ADR-0037), else "Restart Now…".
fn offer_for(pid: u32, servers: &[ServerSeen]) -> UpgradeOffer {
    if servers.iter().any(|s| s.pid == pid && s.takeover_proto > 0) {
        UpgradeOffer::Upgrade
    } else {
        UpgradeOffer::RestartNow
    }
}
