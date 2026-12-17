//! An upgrade as the new build's window sees it: what the banner offers an older server (the keeper's answer),
//! the run on a background thread, and its outcomes: a takeover (connect as launched), another upgrade in
//! progress (Try Again), or a failure (connect as a launch does; while the older server serves, ADR-0037's
//! End Old Terminals… and Keep Old Build). No connect after an upgrade starts a server.

use std::thread;

use crossbeam_channel::bounded;
use witty_protocol::AttachTo;

use super::super::banner::server_status;
use super::super::{ClientApp, Confirmed, Dialog};
use crate::banner::{UpgradeOffer, older_server};
use crate::conn::{ConnState, Connection, ServerStart};
use crate::upgrade::{Ran, TakeOver, UPGRADE_QUESTION, UpgradeBanner, end_old_question, offer_for};

impl ClientApp {
    /// From `logic`: asks the keeper about an older server this window reached, once per connection, and takes up
    /// the keeper's answer and the end of an upgrade this window ran.
    pub(in crate::app) fn poll_upgrade(&mut self) {
        self.leave_silent_upgrade(std::time::Instant::now());
        self.say_refused();
        self.ask_about_older_server();
        self.upgrade.poll_offer();
        if let Some(ran) = self.upgrade.poll_run() {
            self.upgrade_ran(ran);
        }
        // A server of this build welcomed the window after all (there was nothing to take over, so the new one
        // started plain): no failure to show.
        if self.upgrade.failed()
            && self.conn_state() == Some(ConnState::Ready)
            && !self.reached_older_server()
        {
            self.upgrade.forget_run();
        }
    }

    /// Whether this window's server connection is to an older server: refused by it, or welcomed at an older protocol.
    fn reached_older_server(&self) -> bool {
        let negotiated = self.server.conn().and_then(Connection::proto);
        older_server(&server_status(&self.server), negotiated)
    }

    /// Starts asking the keeper whether the older server this window reached can hand over.
    fn ask_about_older_server(&mut self) {
        if !self.upgrade.unasked() || !self.reached_older_server() {
            return;
        }
        let Some(pid) = self.server.conn().and_then(Connection::server_pid) else {
            // Not identified: it cannot be matched to the keeper's list.
            self.upgrade.offer_known(UpgradeOffer::RestartNow);
            return;
        };
        let (tx, rx) = bounded(1);
        let port = std::sync::Arc::clone(&self.upgrader);
        let ctx = self.ctx.clone();
        let spawned = thread::Builder::new()
            .name("witty-upgrade-ask".into())
            .spawn(move || {
                let _ = tx.send(offer_for(pid, &port.servers()));
                ctx.request_repaint();
            });
        match spawned {
            Ok(_) => self.upgrade.asking(rx),
            Err(e) => {
                tracing::warn!(error = %e, "could not ask the keeper about the server");
                self.upgrade.offer_known(UpgradeOffer::RestartNow);
            }
        }
    }

    /// What the banner offers for an older server.
    pub(in crate::app) fn upgrade_offer(&self) -> UpgradeOffer {
        self.upgrade.offer()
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
        let old = self.server.conn().and_then(Connection::server_pid);
        let (tx, rx) = bounded(1);
        let port = std::sync::Arc::clone(&self.upgrader);
        let ctx = self.ctx.clone();
        let spawned = thread::Builder::new()
            .name("witty-upgrade".into())
            .spawn(move || {
                let outcome = port.take_over();
                let held = match (&outcome, old) {
                    (TakeOver::Done(_), _) | (_, None) => Vec::new(),
                    (_, Some(pid)) => port.held_terminals(pid),
                };
                let _ = tx.send(Ran::new(outcome, held));
                ctx.request_repaint();
            });
        match spawned {
            Ok(_) => self.upgrade.running(rx),
            Err(e) => self
                .upgrade
                .run_failed(format!("could not start the upgrade: {e}"), Vec::new()),
        }
    }

    /// The upgrade ended: after a takeover the window asks for what it was launched for; after a failure it connects
    /// as a launch does; neither starts a server. Another upgrade in progress leaves the connection as it is.
    fn upgrade_ran(&mut self, ran: Ran) {
        let (outcome, held) = ran.into_parts();
        tracing::info!(?outcome, "the upgrade ended");
        match outcome {
            TakeOver::Done(_) => {
                self.upgrade.forget_run();
                self.reconnect_as_launched(ServerStart::Never);
            }
            TakeOver::Busy(_) => self.upgrade.run_busy(),
            TakeOver::Failed(line) => {
                self.upgrade.run_failed(line, held);
                self.reconnect_to(&AttachTo::Default, ServerStart::Never);
            }
        }
    }

    /// The banner's "Try Again" after another upgrade was in progress: connects again (never starting a server);
    /// the server that answers says what the banner offers.
    pub(in crate::app) fn try_upgrade_again(&mut self) {
        self.upgrade.forget_run();
        self.reconnect_to(&AttachTo::Default, ServerStart::Never);
    }

    /// The banner's "End Old Terminals…": asks, listing what the keeper holds for the older server.
    pub(in crate::app) fn ask_end_old_terminals(&mut self) {
        let text = end_old_question(self.upgrade.held());
        self.open_dialog(Dialog::Confirm {
            text,
            ok: "End Old Terminals",
            then: Confirmed::RestartServer,
        });
    }

    /// Forgets the upgrade this window ran (Restart Now, End Old Terminals: the older server is stopped).
    pub(in crate::app) fn forget_upgrade_run(&mut self) {
        self.upgrade.forget_run();
    }

    /// The banner an upgrade puts up in place of the connection's, if any.
    pub(in crate::app) fn upgrade_banner(&self) -> UpgradeBanner {
        let ready = self.conn_state() == Some(ConnState::Ready);
        self.upgrade.banner(ready, self.reached_older_server())
    }
}
