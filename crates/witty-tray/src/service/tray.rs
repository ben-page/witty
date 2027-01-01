//! The tray-icon half of the service loop: the menu's actions, the model the icon shows, and the
//! desktop-services report.

use std::time::{Instant, SystemTime};

use witty_protocol::{ClientMsg, OverviewRequest, TerminalId, WireText};

use super::{Loop, PAUSE_DAY, PAUSE_HOUR};
use crate::launch::{Launch, Launcher};
use crate::menu::{MenuState, TrayAction, refresh_menu, tray_model};
use crate::ports::ConfigWriter;
use crate::services_check::{ServiceCheck, hint_for};

impl<L: Launcher, W: ConfigWriter> Loop<'_, L, W> {
    pub(super) fn menu(&mut self, id: u32, token: Option<String>, now: Instant) {
        // Ids are stable across rebuilds, so a click from a menu the host showed before the last rebuild still
        // means what it showed, or nothing (a terminal that has gone, the header).
        let Some(action) = self.actions.get(id).cloned() else {
            tracing::debug!(id, "a menu id this menu does not have");
            return;
        };
        match action {
            TrayAction::Reveal(term) => self.reveal(term, token, now),
            TrayAction::Workspace(workspace) => {
                self.ask(token, now, |activation_token| ClientMsg::RaiseWorkspace {
                    workspace,
                    activation_token,
                });
            }
            TrayAction::OpenOverview => {
                self.ask(token, now, |activation_token| ClientMsg::ShowOverview {
                    activation_token,
                    request: OverviewRequest::Show,
                });
            }
            TrayAction::CloseAll => {
                self.ask(token, now, |activation_token| ClientMsg::ShowOverview {
                    activation_token,
                    request: OverviewRequest::ConfirmQuitAll,
                });
            }
            TrayAction::NewWindow => {
                let token = self.click_token_for(token);
                self.launch(Launch::NewWorkspace, token);
            }
            TrayAction::ClearNotifications => {
                let actions = self.policy.clear_all();
                self.apply(actions);
            }
            TrayAction::PauseHour => self.pause(Some((self.wall)() + PAUSE_HOUR)),
            TrayAction::PauseUntilTomorrow => {
                let wall = (self.wall)();
                let until = (self.midnight)(wall).unwrap_or_else(|| {
                    tracing::warn!("the local midnight is unknown; pausing for a day");
                    wall + PAUSE_DAY
                });
                self.pause(Some(until));
            }
            TrayAction::Resume => self.pause(None),
            TrayAction::HideUntilRestart => self.hide(),
            TrayAction::HidePermanently => {
                if let Err(e) = self.writer.hide_permanently() {
                    tracing::warn!(error = %e, "could not turn the tray icon off in the settings");
                }
                self.hide();
            }
        }
    }

    pub(super) fn reveal(&mut self, term: TerminalId, token: Option<String>, now: Instant) {
        self.ask(token, now, |activation_token| ClientMsg::Reveal {
            term,
            activation_token,
        });
    }

    pub(super) fn pause(&mut self, until: Option<SystemTime>) {
        self.policy.pause_until(until);
        self.refresh_tray();
    }

    /// Ends a pause whose wall-clock end has passed, and the menu offers Pause again. It runs before anything else
    /// is decided, so a notification after a resume from sleep is not dropped while the timer has yet to wake.
    pub(super) fn end_pause_if_due(&mut self) {
        if self.policy.end_pause_if_due((self.wall)()) {
            self.refresh_tray();
        }
    }

    /// Hides the icon until `follow` drops or starts one: it gets no models meanwhile.
    pub(super) fn hide(&mut self) {
        self.hidden = true;
        if let Some(icon) = &self.icon {
            icon.hide();
        }
    }

    /// Rebuilds the menu from the last view; the tray gets the model only when it changed, and none while hidden
    /// (the last model sent stays the one compared with, so a model never sent is never taken for sent).
    pub(super) fn refresh_tray(&mut self) {
        let Some(icon) = &self.icon else {
            return;
        };
        let state = MenuState {
            paused: self.policy.paused(),
        };
        if self.hidden {
            // The actions still follow the view: the host may deliver a click from the menu it showed before.
            self.actions = tray_model(&self.view, &state).1;
            return;
        }
        let (actions, changed) = refresh_menu(&self.view, &state, &mut self.model);
        self.actions = actions;
        if let Some(model) = changed {
            icon.set(model);
        }
    }

    /// Reports the services to the server with a hint for what is missing, once ever per service and only at the first
    /// check: a tray or notification service that goes away later was there, so there is nothing to install. A service the
    /// helper does not use (disabled, or failed to start) gets no hint and is reported as present: nothing is
    /// missing for what the user turned off, so the Overview shows no standing line for it.
    pub(super) fn desktop_services(&mut self, c: ServiceCheck) {
        let wanted = ServiceCheck {
            tray_host: c.tray_host || self.icon.is_none(),
            notification_service: c.notification_service || self.notes.is_none(),
        };
        let first = !std::mem::replace(&mut self.checked, true);
        let hint = first.then(|| hint_for(wanted, self.hints)).flatten();
        // Recorded first, so a crash right after the message never repeats the hint.
        if hint.is_some() {
            self.hints.told_tray |= !wanted.tray_host;
            self.hints.told_notifications |= !wanted.notification_service;
            if let Err(e) = self.hint_store.save(self.hints) {
                tracing::warn!(error = %e, "could not record the desktop-services hint");
            }
        }
        let _ = self.out.send(ClientMsg::DesktopServices {
            tray_host: wanted.tray_host,
            notification_service: wanted.notification_service,
            // Display text: at most two fixed sentences, pinned under the cap (`services_check.rs`).
            hint: hint.map(WireText::cut),
        });
    }
}
