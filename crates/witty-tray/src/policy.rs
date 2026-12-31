//! The notification policy: which attention changes and program notifications become desktop notifications.
//!
//! Pure: the helper feeds it every `OverviewView` and program notification with the current time, and acts on the
//! returned [`NotifyAction`]s. Bodies are escaped only when the notification service renders markup, which the helper
//! sets with [`NotifyPolicy::set_markup`] from the service's capabilities.
//!
//! A program notification for a terminal the view does not have yet is held, at most eight of them and each at most
//! the two-second program window old; the next view decides each before its own status changes, so the notification
//! and the Needs-you it caused are one notification. One still absent at that view is dropped, and so is one that
//! arrives while paused or disabled, because it is never held. Every text is passed through [`clean`], which trims
//! whitespace from both ends before it caps the length, so leading whitespace never counts toward a cap.
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use crate::model::Expiry;
use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime};
use witty_config::{NotificationSettings, NotifyWhen};
use witty_protocol::{
    AttentionView, NotificationView, OccasionView, OverviewTerminal, OverviewView, StatusView,
    TerminalId, UrgencyView, asks_line,
};

mod on_screen;
mod questions;
mod text;
use questions::Questions;
pub use text::notification_text;
pub(crate) use text::{clean, escape};

/// A program notification and the Needs-you it causes are one event when they land within this long.
const PROGRAM_WINDOW: Duration = Duration::from_secs(2);
/// The most program notifications held for terminals the view does not have yet.
const MAX_HELD: usize = 8;
/// The longest summary, in characters.
const MAX_SUMMARY: usize = 100;
/// The longest status message or program body, in characters.
pub(crate) const MAX_MESSAGE: usize = 200;
/// The longest workspace name, in characters.
const MAX_WORKSPACE: usize = 100;

/// What the helper should do with the notification service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyAction {
    /// Show a notification; the helper reports the service's id back with [`NotifyPolicy::shown`].
    Show {
        /// The terminal it is about.
        term: TerminalId,
        /// The workspace name (plain text).
        workspace: String,
        /// The summary (plain text).
        summary: String,
        /// The body (escaped when the service renders markup).
        body: String,
        /// The freedesktop urgency: 0 low, 1 normal, 2 critical.
        urgency: u8,
        /// When it goes away by itself: a Needs you never does (Witty withdraws it when the user looks, so it waits
        /// for a user who was away, without critical urgency's breaking through Do Not Disturb).
        expiry: Expiry,
    },
    /// Close the notification the service numbered this.
    Close(u32),
}

/// Decides which notifications to show and withdraw.
#[derive(Debug, Default)]
pub struct NotifyPolicy {
    /// Whether a view has been seen; the first only primes `status`.
    primed: bool,
    /// Each terminal's status in the last view.
    status: HashMap<TerminalId, StatusView>,
    /// Each terminal's `looking` in the last view; a terminal first seen looking is not an edge.
    looking: HashMap<TerminalId, bool>,
    /// Notifications on screen, by the service's id.
    on_screen: HashMap<u32, TerminalId>,
    /// When a program notification last showed for a terminal, forgotten after [`PROGRAM_WINDOW`].
    last_program: HashMap<TerminalId, Instant>,
    /// The questions agents ask the user about their messages.
    questions: Questions,
    /// Program notifications for terminals not yet in a view, oldest first, with when each came; the next view
    /// decides them.
    held: Vec<(NotificationView, Instant)>,
    /// Shows decided but not yet reported back ([`NotifyPolicy::shown`] or [`NotifyPolicy::show_failed`]), per
    /// terminal.
    in_flight: HashMap<TerminalId, u32>,
    /// How many of a terminal's in-flight shows were withdrawn before they arrived (the oldest ones: the service
    /// reports in order).
    doomed: HashMap<TerminalId, u32>,
    paused_until: Option<SystemTime>,
    markup: bool,
}

/// Every terminal of a view with the name of its workspace.
fn terminals(view: &OverviewView) -> impl Iterator<Item = (&OverviewTerminal, &str)> {
    view.workspaces.iter().flat_map(|w| {
        let tabs = w.tabs.iter().flat_map(|t| t.terminals.iter());
        tabs.chain(w.scratch_terminal.iter())
            .map(|t| (t, w.name.as_str()))
    })
}

pub(crate) fn label(status: StatusView) -> &'static str {
    match status {
        StatusView::NeedsYou => "Needs you",
        StatusView::Failed => "Failed",
        StatusView::Done => "Done",
        StatusView::GoneQuiet => "Gone quiet",
        StatusView::Working => "Working",
        StatusView::NewOutput => "New output",
        StatusView::Idle => "",
    }
}

fn status_enabled(status: StatusView, s: &NotificationSettings) -> bool {
    match status {
        StatusView::NeedsYou => s.needs_you,
        StatusView::Failed => s.failed,
        StatusView::Done => s.done,
        StatusView::GoneQuiet => s.gone_quiet,
        StatusView::Working => s.working,
        StatusView::NewOutput => s.new_output,
        StatusView::Idle => false,
    }
}

impl NotifyPolicy {
    /// A policy that has seen nothing and is not paused.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets whether the notification service renders markup (its capabilities list `body-markup`); bodies are
    /// escaped only then. Default false.
    pub fn set_markup(&mut self, markup: bool) {
        self.markup = markup;
    }

    /// Whether bodies are escaped for a notification service that renders markup ([`NotifyPolicy::set_markup`]).
    pub fn markup(&self) -> bool {
        self.markup
    }

    /// Takes a new view: the notifications its status changes and its agents' new questions about messages call for (one
    /// for each question: see [`questions`]), and the closes for terminals that are
    /// looked at (unless `when = Always`) or gone. The first view only primes.
    ///
    /// It first decides the held program notifications ([`NotifyPolicy::on_program`]) younger than
    /// [`PROGRAM_WINDOW`] whose terminal it has, before that terminal's status, so one and the Needs-you it caused stay
    /// one notification. It drops the rest.
    pub fn on_view(
        &mut self,
        view: &OverviewView,
        s: &NotificationSettings,
        now: Instant,
    ) -> Vec<NotifyAction> {
        let mut out = Vec::new();
        for (n, held_at) in std::mem::take(&mut self.held) {
            if now.saturating_duration_since(held_at) < PROGRAM_WINDOW
                && terminals(view).any(|(t, _)| t.view.id == n.term)
            {
                out.extend(self.on_program(&n, view, s, now));
            }
        }
        let first = !self.primed;
        self.primed = true;
        let was = std::mem::take(&mut self.status);
        let was_looking = std::mem::take(&mut self.looking);
        let mut present = HashMap::new();
        let mut looked_at = Vec::new();
        let mut new_shows = Vec::new();
        for (t, ws) in terminals(view) {
            let id = t.view.id;
            let status = t.view.status;
            present.insert(id, t.looking);
            self.looking.insert(id, t.looking);
            if t.looking && was_looking.get(&id) == Some(&false) {
                looked_at.push(id);
            }
            self.status.insert(id, status);
            let changed = !first && was.get(&id).copied().unwrap_or_default() != status;
            let asks = t.view.asking();
            let answered_here = t.looking && s.when != NotifyWhen::Always;
            let show = if self.questions.see(t, first, answered_here, now) {
                let line = asks.map(|other| asks_line(other));
                self.event_show(t, ws, (StatusView::NeedsYou, line.as_deref()), s, now)
            } else if changed && !self.questions.covers_status(id, status, now) {
                self.event_show(t, ws, (status, t.view.status_msg.as_deref()), s, now)
            } else {
                None
            };
            if let Some(show) = show {
                self.questions.noticed(id);
                new_shows.push(id);
                out.push(show);
            }
        }
        self.withdraw(&present, &looked_at, new_shows, now, &mut out);
        out
    }

    /// The notification a terminal's change to a new status, or its question as [`StatusView::NeedsYou`], earns with
    /// its message, if any: the status is wanted, notifications are on and not paused, the user is not looking, and
    /// the program's own notification did not cover the event.
    fn event_show(
        &mut self,
        t: &OverviewTerminal,
        ws: &str,
        (status, message): (StatusView, Option<&str>),
        s: &NotificationSettings,
        now: Instant,
    ) -> Option<NotifyAction> {
        let id = t.view.id;
        let paused = self.paused();
        let wanted = match t.attention {
            AttentionView::Muted => false,
            AttentionView::Watched => status != StatusView::Idle,
            AttentionView::Normal => status_enabled(status, s),
        };
        let seen = t.looking && s.when == NotifyWhen::Unfocused;
        // One event, one notification: the program notification covers a single Needs-you.
        let same_event = status == StatusView::NeedsYou
            && self
                .last_program
                .remove(&id)
                .is_some_and(|at| now.saturating_duration_since(at) < PROGRAM_WINDOW);
        if same_event {
            self.questions.noticed(id);
        }
        if wanted && s.enabled && !paused && !seen && !same_event {
            let (summary, body, workspace) =
                notification_text(&t.view.title, label(status), message, ws, self.markup);
            Some(NotifyAction::Show {
                term: id,
                workspace,
                summary,
                body,
                urgency: 1,
                expiry: if status == StatusView::NeedsYou {
                    Expiry::Never
                } else {
                    Expiry::ServiceDefault
                },
            })
        } else {
            None
        }
    }

    /// Withdraws what the user has just looked at and what has no terminal, and records this view's shows.
    fn withdraw(
        &mut self,
        present: &HashMap<TerminalId, bool>,
        looked_at: &[TerminalId],
        new_shows: Vec<TerminalId>,
        now: Instant,
        out: &mut Vec<NotifyAction>,
    ) {
        // Withdraw what the user has just looked at (looking going false to true, whatever `when` or the program's
        // occasion) and what has no terminal. A notification shown while looking stays until the user looks away
        // and back.
        let mut closing: Vec<u32> = self
            .on_screen
            .iter()
            .filter(|(_, term)| !present.contains_key(term) || looked_at.contains(term))
            .map(|(id, _)| *id)
            .collect();
        closing.sort_unstable();
        for id in closing {
            self.on_screen.remove(&id);
            out.insert(0, NotifyAction::Close(id));
        }
        // Shows still on their way for a withdrawn terminal are closed when they arrive; this view's own shows
        // were decided after the withdrawal.
        for (term, n) in &self.in_flight {
            if !present.contains_key(term) || looked_at.contains(term) {
                self.doomed.insert(*term, *n);
            }
        }
        for term in new_shows {
            *self.in_flight.entry(term).or_default() += 1;
        }
        self.last_program.retain(|t, at| {
            present.contains_key(t) && now.saturating_duration_since(*at) < PROGRAM_WINDOW
        });
        self.questions.retain(|t| present.contains_key(t));
    }

    /// Takes a notification a program raised (OSC 9, 99 or 777). It needs `program` and `enabled`, an unmuted terminal
    /// in `view`, and that the terminal is not looked at, unless `when = Always` or the program asked for
    /// `Occasion::Always`. It shows nothing for a question of its agent the user was notified of already.
    ///
    /// One for a terminal not in `view` (it can come before the view that has a new terminal) is held for the next
    /// [`NotifyPolicy::on_view`] to decide; at most [`MAX_HELD`] are held, the oldest going first.
    pub fn on_program(
        &mut self,
        n: &NotificationView,
        view: &OverviewView,
        s: &NotificationSettings,
        now: Instant,
    ) -> Vec<NotifyAction> {
        let Some((t, ws)) = terminals(view).find(|(t, _)| t.view.id == n.term) else {
            if self.paused() || !s.enabled || !s.program {
                return Vec::new();
            }
            if self.held.len() >= MAX_HELD {
                self.held.remove(0);
            }
            self.held.push((n.clone(), now));
            return Vec::new();
        };
        let always = n.occasion == Some(OccasionView::Always) || s.when == NotifyWhen::Always;
        if !s.enabled
            || !s.program
            || t.attention == AttentionView::Muted
            || self.paused()
            || (t.looking && !always)
            || self.questions.covers_program(n.term, now)
        {
            return Vec::new();
        }
        let own = n.title.as_deref().unwrap_or_default();
        let title = if clean(own, MAX_SUMMARY).is_empty() {
            &t.view.title
        } else {
            own
        };
        let (summary, body, workspace) =
            notification_text(title, "", Some(&n.body), ws, self.markup);
        let urgency = match n.urgency {
            Some(UrgencyView::Low) => 0,
            Some(UrgencyView::Critical) => 2,
            Some(UrgencyView::Normal) | None => 1,
        };
        self.questions.noticed(n.term);
        self.last_program.insert(n.term, now);
        *self.in_flight.entry(n.term).or_default() += 1;
        vec![NotifyAction::Show {
            term: n.term,
            workspace,
            summary,
            body,
            urgency,
            expiry: Expiry::ServiceDefault,
        }]
    }

    /// Pauses notifications until the wall-clock time `until`; `None` resumes. Events during a pause are dropped,
    /// not queued. The pause lasts until the caller ends it ([`NotifyPolicy::end_pause_if_due`]).
    pub fn pause_until(&mut self, until: Option<SystemTime>) {
        self.paused_until = until;
    }

    /// The pause's end, `None` when not paused. A pause that has run out reports its end until
    /// [`NotifyPolicy::end_pause_if_due`] or [`NotifyPolicy::pause_until`] clears it.
    pub fn pause_ends(&self) -> Option<SystemTime> {
        self.paused_until
    }

    /// Whether notifications are paused: a pause end is set.
    pub fn paused(&self) -> bool {
        self.paused_until.is_some()
    }

    /// Ends a pause whose end is at or before the wall-clock time `wall`; returns whether it did.
    pub fn end_pause_if_due(&mut self, wall: SystemTime) -> bool {
        let due = self.paused_until.is_some_and(|end| end <= wall);
        if due {
            self.paused_until = None;
        }
        due
    }
}

#[cfg(test)]
mod tests;
