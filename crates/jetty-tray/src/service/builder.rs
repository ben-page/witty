//! The builder methods of [`TrayService`]: what a caller sets before [`TrayService::run`].

use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;

#[cfg(test)]
use super::Event;
use super::TrayService;
use crate::launch::Launcher;
use crate::ports::{ClickToken, ConfigWriter, NotificationClient, Notifier, Starter, TrayIcon};
use crate::settings_notice::SettingsError;
use crate::shown::ShownRecord;

impl<N, T, L, W> TrayService<N, T, L, W>
where
    N: Notifier + 'static,
    T: TrayIcon + 'static,
    L: Launcher,
    W: ConfigWriter,
{
    /// Runs `hook` on every event `select!` returns, before the loop checks the bus again: the one window a test
    /// cannot reach from outside the loop.
    #[cfg(test)]
    #[must_use]
    pub(super) fn with_after_select(mut self, hook: impl FnMut(&Event) + Send + 'static) -> Self {
        self.after_select = Some(Box::new(hook));
        self
    }

    /// Sets how long [`TrayService::run`] waits at its end for the notification worker (`EXIT_WAIT` by default).
    #[must_use]
    pub fn with_exit_wait(mut self, wait: Duration) -> Self {
        self.exit_wait = wait;
        self
    }

    /// The settings errors at start: held until the first Overview, which decides on them (with no window open
    /// they are announced: the server also restarts the helper with no window).
    #[must_use]
    pub fn with_settings_errors(mut self, errors: Vec<SettingsError>) -> Self {
        self.settings_errors = errors;
        self
    }

    /// The record of the notifications on screen ([`RecordingNotifier`](crate::RecordingNotifier) keeps it): the
    /// service forgets a notification the user closed, so the next helper does not close it again.
    #[must_use]
    pub fn with_shown_record(mut self, record: ShownRecord) -> Self {
        self.shown_record = Some(record);
        self
    }

    /// Makes a token for a tray or notification click the host gave none for (none by default). It is asked only
    /// for such a click, at most once per click; never for a window launch the server asked for.
    #[must_use]
    pub fn with_click_token(mut self, click_token: Box<dyn ClickToken>) -> Self {
        self.click_token = click_token;
        self
    }

    /// The timer that wakes the loop when a pause ends: given a deadline in the clock's time (the `clock` of
    /// [`TrayService::run`]), it returns a channel that fires once at or after it. The default is
    /// [`crossbeam_channel::at`].
    #[must_use]
    pub fn with_timer(
        mut self,
        timer: impl Fn(Instant) -> Receiver<Instant> + Send + 'static,
    ) -> Self {
        self.timer = Box::new(timer);
        self
    }

    /// Lets the service start the notification client and the tray icon when `Inputs::enabled` turns them on.
    #[must_use]
    pub fn with_starters(
        mut self,
        notifier: impl Starter<NotificationClient<N>> + Send + 'static,
        tray: impl Starter<T> + Send + 'static,
    ) -> Self {
        self.notifier_starter = Some(Box::new(notifier));
        self.tray_starter = Some(Box::new(tray));
        self
    }
}
