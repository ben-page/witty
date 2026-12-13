//! The takeover the new build's window offers and runs (ADR-0037): whether the keeper was asked about the older
//! server and what the banner offers it, the upgrade this window ran, and the banner an upgrade puts up in place of
//! the connection's (both sides').

use crossbeam_channel::{Receiver, TryRecvError};

use super::{Ask, Old, Ran, Run, ServerSeen, TakeOver, UpgradeBanner, UpgradeUi, text};
use crate::banner::{BannerAction, UpgradeOffer};

impl UpgradeUi {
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
