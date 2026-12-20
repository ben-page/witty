//! The notification half of the service loop: the notification client's events and answers, the settings
//! notice, and the shows and closes the policy decides.

use std::time::Instant;

use super::servers::{Answer, Settled};
use super::worker::{Early, NoteDone};
use super::{Loop, Subject};
use crate::launch::Launcher;
use crate::model::{Notification, NotificationEvent};
use crate::policy::NotifyAction;
use crate::ports::ConfigWriter;
use crate::settings_notice::{Conditions, NoticeAction, SettingsError};
use witty_protocol::{ClientMsg, OverviewRequest};

impl<L: Launcher, W: ConfigWriter> Loop<'_, L, W> {
    pub(super) fn note(&mut self, event: NotificationEvent, now: Instant) {
        match event {
            NotificationEvent::Clicked { id, token } => match self.policy.term_of(id) {
                Some(term) => self.reveal(term, token, now),
                // As a click on the tray icon: an open Overview window is raised, else the server asks for one.
                None if self.notice.is_ours(id) => {
                    self.ask(token, now, |activation_token| ClientMsg::ShowOverview {
                        activation_token,
                        request: OverviewRequest::Show,
                    });
                }
                None => self
                    .early
                    .push(id, NotificationEvent::Clicked { id, token }, now),
            },
            NotificationEvent::Closed { id } => {
                if self.policy.term_of(id).is_some() {
                    self.policy.closed(id);
                    self.forget_shown(id);
                } else if self.notice.is_ours(id) {
                    self.notice.closed(id);
                    self.forget_shown(id);
                } else {
                    // Not forgotten yet: replayed through here once the show's id is known.
                    self.early.push(id, NotificationEvent::Closed { id }, now);
                }
            }
            NotificationEvent::ServerChanged { owner } => self.server_changed(owner, now),
        }
    }

    /// The notification `id` of the current client closed: the record forgets it (the id is the current server's).
    pub(super) fn forget_shown(&self, id: u32) {
        if let (Some(record), Some(server)) = (
            &self.shown_record,
            self.notes.as_ref().and_then(|n| n.servers.current()),
        ) {
            record.forget(id, server);
        }
    }

    /// The notification server's name has a new owner (`owner`, or none). Every id on screen was the old
    /// server's (the settings notice's too), and a click or a look carrying one must reveal and close nothing:
    /// they are forgotten, and closed only when the client goes away, at the old server. So are the clicks
    /// waiting for an id. As at start, the new server is assumed to render markup until it says otherwise. Shows
    /// the new owner answered before this event reached the loop are tracked now.
    pub(super) fn server_changed(&mut self, owner: Option<String>, now: Instant) {
        tracing::info!(owner = owner.as_deref(), "the notification server changed");
        self.generation += 1;
        let mut forgotten = self.policy.forget_on_screen();
        forgotten.extend(self.notice.forget_shown());
        // Every signal of the old server came before this event (one queue, in the bus's order), so what is
        // buffered here was meant for it. A click that arrives after this and waits for an id is the new
        // server's: ids are unique per server, so replaying it when a show gets that id is right.
        self.early = Early::default();
        self.policy.set_markup(true);
        let Some(notes) = &mut self.notes else {
            return;
        };
        notes.read_capabilities(self.generation);
        for s in notes.servers.changed(owner, &forgotten) {
            self.settle(s, now);
        }
    }

    pub(super) fn worker_done(&mut self, done: NoteDone, now: Instant) {
        match done {
            NoteDone::Markup { markup, generation } if generation == self.generation => {
                self.policy.set_markup(markup);
            }
            NoteDone::Markup { .. } => {
                // Read before the notification server changed: perhaps the old server's answer. The new one's
                // follows; until then markup is assumed.
                tracing::debug!("a capabilities answer from before a server change is dropped");
            }
            NoteDone::Shown {
                subject,
                id,
                server,
            } => {
                self.answered(
                    Answer::Shown {
                        subject,
                        id,
                        server,
                    },
                    now,
                );
            }
            NoteDone::Failed { subject } => self.answered(Answer::Failed { subject }, now),
        }
    }

    /// Takes the worker's answer to a show: it is tracked only if the current server gave it (`servers.rs`).
    pub(super) fn answered(&mut self, a: Answer, now: Instant) {
        let Some(notes) = &mut self.notes else {
            // No client to trust an id from (unreachable: answers come from the current worker).
            let (Answer::Shown { subject, .. } | Answer::Failed { subject }) = a;
            self.settle_failed(subject);
            return;
        };
        for s in notes.servers.answer(a) {
            self.settle(s, now);
        }
    }

    pub(super) fn settle(&mut self, s: Settled, now: Instant) {
        match s {
            Settled::Ours {
                subject,
                id,
                server,
            } => {
                let events = self.early.take(id, now);
                if self.settle_shown(subject, id) {
                    for e in events {
                        self.note(e, now);
                    }
                } else if let Some(notes) = &self.notes {
                    // Withdrawn (looked at, ended, cleared) while it was on its way.
                    notes.close(id, &server);
                }
            }
            Settled::Stale { subject, id } => {
                // A server that has been replaced gave this id: not tracked, so a click can never reveal through
                // another server's notification of that number. The terminal's show is settled; the notification
                // is closed at its server when the client goes away.
                tracing::debug!(
                    id,
                    "a notification answered by a replaced server is not tracked"
                );
                self.settle_failed(subject);
            }
            Settled::Failed { subject } => self.settle_failed(subject),
        }
    }

    /// Records that the notification for `subject` is on screen as `id`; false when it was withdrawn meanwhile.
    pub(super) fn settle_shown(&mut self, subject: Subject, id: u32) -> bool {
        match subject {
            Subject::Terminal(term) => self.policy.shown(term, id),
            Subject::Settings => self.notice.shown(id),
        }
    }

    /// Settles the show for `subject` as failed.
    pub(super) fn settle_failed(&mut self, subject: Subject) {
        match subject {
            Subject::Terminal(term) => self.policy.show_failed(term),
            Subject::Settings => self.notice.show_failed(),
        }
    }

    /// A settings reload left `errors` ([`SettingsNotice::on_reload`]): a clean one withdraws the notice; errors
    /// show or replace it when no window shows a workspace and notifications are not paused, and are recorded as
    /// seen (withdrawing a notice for another set) when one does. Before the first Overview they are held for it.
    pub(super) fn settings_reloaded(&mut self, errors: &[SettingsError]) {
        let actions = self.notice.on_reload(errors, self.notice_conditions());
        self.apply_notice(actions);
    }

    /// What the settings notice decides by: whether a window shows a workspace in the last Overview,
    /// whether notifications are paused, and whether the service renders markup.
    pub(super) fn notice_conditions(&self) -> Conditions {
        Conditions {
            window_open: self.view.workspaces.iter().any(|w| w.window.is_some()),
            paused: self.policy.paused(),
            markup: self.policy.markup(),
        }
    }

    pub(super) fn apply_notice(&mut self, actions: Vec<NoticeAction>) {
        for a in actions {
            match a {
                NoticeAction::Show(note) => {
                    let sent = self
                        .notes
                        .as_ref()
                        .is_some_and(|notes| notes.show(Subject::Settings, note));
                    if !sent {
                        // No client, or the queue is full: settled now, never left in flight.
                        self.notice.show_not_sent();
                    }
                }
                NoticeAction::Close(id) => self.close_current(id),
            }
        }
    }

    pub(super) fn apply(&mut self, actions: Vec<NotifyAction>) {
        let Some(notes) = &self.notes else {
            // No client: a show decided now is settled as failed, never left in flight.
            for a in actions {
                if let NotifyAction::Show { term, .. } = a {
                    self.policy.show_failed(term);
                }
            }
            return;
        };
        for a in actions {
            match a {
                NotifyAction::Show {
                    term,
                    workspace,
                    summary,
                    body,
                    urgency,
                    expiry,
                } => {
                    let note = Notification {
                        workspace,
                        summary,
                        body,
                        urgency,
                        expiry,
                    };
                    if !notes.show(Subject::Terminal(term), note) {
                        self.policy.show_failed(term);
                    }
                }
                NotifyAction::Close(id) => self.close_current(id),
            }
        }
    }

    /// Closes the tracked notification `id` at the current server: every id on screen is its own, the others are
    /// never tracked.
    pub(super) fn close_current(&self, id: u32) {
        let Some(notes) = &self.notes else {
            return;
        };
        if let Some(server) = notes.servers.current() {
            notes.close(id, server);
        } else {
            tracing::debug!(id, "no notification server to close an id at");
        }
    }
}
