//! The decision for the settings-error notice: when `config.toml` reloads with errors and no window is open to
//! show them, the tray helper posts one desktop notification; pure, with no I/O.

use std::collections::VecDeque;

use witty_config::ConfigError;

use crate::model::{Expiry, Notification};
use crate::policy::{MAX_MESSAGE, clean, escape};

/// One settings error as the notice knows it. Two errors are the same one when their top-level key and message
/// match: the place is left out, so an edit above an error that moves it does not make it new. The body shows its
/// text: the place and the message (`line:col: message`), or the whole error for one with no place in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsError {
    /// The top-level key the error cost; `None` when it is about no one key.
    key: Option<String>,
    /// The problem without the file or the place; for an error with no place, its whole text.
    message: String,
    /// What the notice's body shows.
    text: String,
}

impl SettingsError {
    /// What the notice's body shows for this error (before it is cut and escaped).
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// What makes two errors the same one.
    #[cfg(test)]
    fn identity(&self) -> (Option<&str>, &str) {
        (self.key.as_deref(), &self.message)
    }

    #[cfg(test)]
    pub(crate) fn of(key: Option<&str>, message: &str, text: &str) -> Self {
        Self {
            key: key.map(str::to_owned),
            message: message.to_owned(),
            text: text.to_owned(),
        }
    }
}

impl From<&ConfigError> for SettingsError {
    /// Uses the error's place and message apart when it has them (a parse or a value error); their message
    /// carries no place (`witty-config` keeps toml's position out of it), so the identity is free of the line.
    fn from(e: &ConfigError) -> Self {
        let key = e.key().map(str::to_owned);
        if let (Some((line, col)), Some(message)) = (e.place(), e.message()) {
            return Self {
                key,
                message: message.to_owned(),
                text: format!("{line}:{col}: {message}"),
            };
        }
        let text = e.to_string();
        Self {
            key,
            message: text.clone(),
            text,
        }
    }
}

/// What tells a set of errors from another: each error's identity, in a fixed order (errors that trade places are
/// the same set).
type Seen = Vec<(Option<String>, String)>;

/// The identities of `errors`, sorted.
fn identities(errors: &[SettingsError]) -> Seen {
    let mut seen: Seen = errors
        .iter()
        .map(|e| (e.key.clone(), e.message.clone()))
        .collect();
    seen.sort_unstable();
    seen
}

/// What the service does for a reload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoticeAction {
    /// Show this notification; its id arrives through [`SettingsNotice::shown`].
    Show(Notification),
    /// Close the notification with this id.
    Close(u32),
}

/// What a decision needs to know besides the errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Conditions {
    /// Whether a window shows a workspace (it shows the errors).
    pub(crate) window_open: bool,
    /// Whether notifications are paused (Pause Notifications).
    pub(crate) paused: bool,
    /// Whether the notification service renders bodies as markup.
    pub(crate) markup: bool,
}

/// Which settings errors were announced, and the notice on screen or on its way. At most one is on screen.
#[derive(Debug, Default)]
pub(crate) struct SettingsNotice {
    /// Until the first Overview: the latest errors (the start's, then each reload's), decided when it arrives.
    held: Option<Vec<SettingsError>>,
    /// The errors already shown, or seen in a window ([`identities`]).
    seen: Seen,
    /// The id of the notice on screen.
    on_screen: Option<u32>,
    /// Shows asked for whose ids have not arrived, oldest first; `true` is still wanted, `false` was withdrawn.
    in_flight: VecDeque<bool>,
}

impl SettingsNotice {
    /// A decision that holds `start` (the errors at the helper's start) for the first Overview: the helper also
    /// starts again with no window open (after a crash, a lost bus, or the setting turned back on).
    pub(crate) fn new(start: &[SettingsError]) -> Self {
        Self {
            held: Some(start.to_vec()),
            ..Self::default()
        }
    }

    /// The actions for a reload that left `errors` (empty when clean). Before the first Overview they are only
    /// held ([`SettingsNotice::on_overview`] decides). A clean load withdraws the notice and clears `seen` whatever
    /// `at` says. Errors with a window open are recorded as seen, and a set other than the seen one withdraws the
    /// notice (the window shows them). With none open, an unseen set replaces the notice, unless notifications
    /// are paused: then nothing is shown and `seen` is left, so a reload after the pause decides again.
    pub(crate) fn on_reload(
        &mut self,
        errors: &[SettingsError],
        at: Conditions,
    ) -> Vec<NoticeAction> {
        if let Some(held) = &mut self.held {
            errors.clone_into(held);
            return Vec::new();
        }
        self.decide(errors, at)
    }

    /// An Overview arrived; `at` is as it shows. The first decides on the errors held until then, as a reload
    /// would; the later ones do nothing.
    pub(crate) fn on_overview(&mut self, at: Conditions) -> Vec<NoticeAction> {
        match self.held.take() {
            Some(errors) => self.decide(&errors, at),
            None => Vec::new(),
        }
    }

    fn decide(&mut self, errors: &[SettingsError], at: Conditions) -> Vec<NoticeAction> {
        let set = identities(errors);
        if !errors.is_empty() {
            if at.window_open {
                if self.seen == set {
                    return Vec::new();
                }
                self.seen = set;
                return self.withdrawn();
            }
            if self.seen == set || at.paused {
                return Vec::new();
            }
        }
        let mut actions = self.withdrawn();
        self.seen = set;
        if let Some(first) = errors.first() {
            let summary = if errors.len() == 1 {
                "config.toml has an error".to_owned()
            } else {
                format!("config.toml has {} errors", errors.len())
            };
            let body = clean(&first.text, MAX_MESSAGE);
            self.in_flight.push_back(true);
            actions.push(NoticeAction::Show(Notification {
                workspace: String::new(),
                summary,
                body: if at.markup { escape(&body) } else { body },
                urgency: 1,
                expiry: Expiry::ServiceDefault,
            }));
        }
        actions
    }

    /// Withdraws the notice: closes the one on screen (the returned action) and dooms those in flight.
    fn withdrawn(&mut self) -> Vec<NoticeAction> {
        for live in &mut self.in_flight {
            *live = false;
        }
        self.on_screen
            .take()
            .map(NoticeAction::Close)
            .into_iter()
            .collect()
    }

    /// The oldest show's id arrived. `false` means it was withdrawn on its way, and the caller closes it.
    pub(crate) fn shown(&mut self, id: u32) -> bool {
        if self.in_flight.pop_front().unwrap_or(false) {
            self.on_screen = Some(id);
            true
        } else {
            false
        }
    }

    /// The oldest show did not happen (no client, a failed call, a stale server). A wanted one is forgotten as
    /// seen, so the next reload with the same errors tries again.
    pub(crate) fn show_failed(&mut self) {
        if self.in_flight.pop_front() == Some(true) {
            self.seen.clear();
        }
    }

    /// The newest show was never sent (the queue was full, or there is no client); unlike
    /// [`SettingsNotice::show_failed`], it settles the newest. A wanted one is forgotten as seen.
    pub(crate) fn show_not_sent(&mut self) {
        if self.in_flight.pop_back() == Some(true) {
            self.seen.clear();
        }
    }

    /// The client is going away: returns the notice on screen, for the caller to close, and dooms those in flight
    /// (closed when they arrive: [`SettingsNotice::shown`] returns false). The errors stay seen.
    pub(crate) fn withdraw(&mut self) -> Option<u32> {
        for live in &mut self.in_flight {
            *live = false;
        }
        self.on_screen.take()
    }

    /// The notification server was replaced: forgets the notice on screen without closing it and returns its id
    /// (the caller closes it at the old server later). Shows in flight are unaffected; the errors stay seen.
    pub(crate) fn forget_shown(&mut self) -> Option<u32> {
        self.on_screen.take()
    }

    /// Whether `id` is the notice on screen.
    pub(crate) fn is_ours(&self, id: u32) -> bool {
        self.on_screen == Some(id)
    }

    /// The service closed the notice (the user dismissed it); its errors stay seen.
    pub(crate) fn closed(&mut self, id: u32) {
        if self.on_screen == Some(id) {
            self.on_screen = None;
        }
    }

    /// The notification client went away: ids on screen and in flight are dropped, `seen` is kept.
    pub(crate) fn forget_on_screen(&mut self) {
        self.on_screen = None;
        self.in_flight.clear();
    }
}

#[cfg(test)]
mod tests;
