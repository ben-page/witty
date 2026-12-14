//! The helper's service loop: server messages and desktop events in, notifications, the tray icon, window
//! launches and server messages out.
//!
//! # Threads
//!
//! [`TrayService::run`] runs on the caller's thread. Once started, the [`Notifier`] and the [`TrayIcon`] each
//! live on a worker thread (`jetty-tray-notify`, `jetty-tray-icon`) that the loop feeds through bounded queues, so
//! a hung notification server or tray host (each bus call may block for seconds) never stops the loop from
//! reading the server. The one exception: a starter (`NotifierStarter`, `TrayStarter`) makes a bus call on the
//! loop's thread when the user turns the setting on, so the loop may block for that call. Notification ids come
//! back from the worker over a channel. The
//! [`Launcher`] and the [`ConfigWriter`] run on the loop's thread: they only spawn a process or replace a file.
//!
//! # The pause timer and the hidden icon
//!
//! The pause ends at a wall-clock time, by the loop's check and by a timer. After every `select!` the loop ends a
//! pause whose end has passed ([`NotifyPolicy::end_pause_if_due`]) before it decides anything. The timer makes the
//! menu offer Pause again with no other event: [`TrayService::with_timer`] takes the function that makes it (by
//! default `crossbeam_channel::at`). The loop arms it for the next slice of the policy's pause (at most
//! [`PAUSE_RECHECK`]) whenever the pause end changes or the timer fires, and disarms it when there is none, so the
//! loop only selects on the returned channel and never blocks on it. The timer is monotonic, and the monotonic
//! clock stops while the machine sleeps, so it never waits more than [`PAUSE_RECHECK`] at once: it wakes at most
//! that much awake time after a resume, and the loop compares the pause end with the wall clock. A wake before the
//! pause ends changes nothing and the timer is armed again for the next slice.
//!
//! A hidden icon (from the menu's hide) keeps its menu actions but gets no models, so the pause ending while it is
//! hidden pushes nothing; a new icon, made when following `[tray] enabled` switches the tray on again, clears the
//! hidden flag and gets the current model.
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

mod follow;
mod notes;
mod servers;
mod tray;
mod worker;

use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Receiver, Sender, TryRecvError, never, select};
use jetty_config::NotificationSettings;
use jetty_protocol::{ClientMsg, OverviewRequest, OverviewView, ServerMsg, TerminalId, WireToken};

use crate::Hints;
use crate::launch::{Launch, Launcher};
use crate::menu::{MenuActions, MenuState, tray_model};
use crate::model::{NotificationEvent, TrayEvent, TrayModel};
use crate::policy::NotifyPolicy;
use crate::ports::{
    ClickToken, ConfigWriter, HintStore, NoClickToken, NotificationClient, Notifier, Starter,
    TrayIcon,
};
use crate::services_check::ServiceCheck;
use crate::settings_notice::{SettingsError, SettingsNotice};
use crate::shown::ShownRecord;
use worker::{Early, IconWorker, NoteDone, NoteWorker, Retired};

/// What a notification is about: the service tracks each by its subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Subject {
    /// A terminal's notification.
    Terminal(TerminalId),
    /// The notice about the settings file ([`SettingsNotice`]).
    Settings,
}

/// How long the activation token of a desktop event is kept for the window launch it may cause.
const TOKEN_KEEP: Duration = Duration::from_secs(5);
/// How long "Pause Notifications → For 1 Hour" pauses.
const PAUSE_HOUR: Duration = Duration::from_hours(1);
/// The pause "Until Tomorrow" falls back to when the local midnight is unknown.
const PAUSE_DAY: Duration = Duration::from_hours(24);
/// The longest the pause timer waits at once (see the module doc).
const PAUSE_RECHECK: Duration = Duration::from_mins(1);
/// The longest the loop waits at its end for the notification worker to make its calls (the closes among them).
pub const EXIT_WAIT: Duration = Duration::from_secs(2);

/// Why [`TrayService::run`] returned; the helper's exit code follows from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The server connection ended (a hang-up, or a message the reader refused).
    ServerGone,
    /// The server sent `WindowClosed`.
    ServerClosed,
    /// The helper said goodbye (`Detach`): nothing left to show, or the settings turned both off.
    Goodbye,
    /// The session bus connection ended. No `Detach` was sent, so the server restarts the helper.
    BusLost,
}

/// What the service listens to besides the server. A closed channel is simply no longer listened to.
#[derive(Debug)]
pub struct Inputs {
    /// Server messages; the loop ends when this closes.
    pub server: Receiver<ServerMsg>,
    /// What the user does with the tray icon.
    pub tray: Receiver<TrayEvent>,
    /// The `[notifications]` settings after each reload; they apply from the next event on.
    pub settings: Receiver<NotificationSettings>,
    /// `([notifications] enabled, [tray] enabled)` after each reload: the icon and the notification client are
    /// dropped or started to match (needs [`TrayService::with_starters`]).
    pub enabled: Receiver<(bool, bool)>,
    /// The desktop-services check, sent once about 3 s after start.
    pub check: Receiver<ServiceCheck>,
    /// Disconnects when the desktop's bus connection ends; `never()` without a bus. The loop then ends at once,
    /// without a `Detach`.
    pub bus_closed: Receiver<()>,
    /// Each reload's errors (empty when the file loaded cleanly).
    pub settings_errors: Receiver<Vec<SettingsError>>,
}

/// The tray helper's service.
pub struct TrayService<N: Notifier, T: TrayIcon, L: Launcher, W: ConfigWriter> {
    notifier: Option<NotificationClient<N>>,
    tray: Option<T>,
    launcher: L,
    writer: W,
    settings: NotificationSettings,
    hints: Hints,
    hint_store: Box<dyn HintStore>,
    notifier_starter: Option<Box<dyn Starter<NotificationClient<N>> + Send>>,
    tray_starter: Option<Box<dyn Starter<T> + Send>>,
    exit_wait: Duration,
    /// Runs on every event `select!` returns, before the loop looks at the bus again (tests only).
    #[cfg(test)]
    after_select: Option<AfterSelect>,
    /// The settings errors at start.
    settings_errors: Vec<SettingsError>,
    /// The record of the notifications on screen, when the helper keeps one.
    shown_record: Option<ShownRecord>,
    /// Makes a token for a click the host gave none for.
    click_token: Box<dyn ClickToken>,
    /// [`TrayService::with_timer`]'s timer.
    timer: Timer,
}

/// A timer: a channel that fires once at or after the deadline, in the clock's time.
type Timer = Box<dyn Fn(Instant) -> Receiver<Instant> + Send>;

impl<N, T, L, W> TrayService<N, T, L, W>
where
    N: Notifier + 'static,
    T: TrayIcon + 'static,
    L: Launcher,
    W: ConfigWriter,
{
    /// A service with the notification client `notifier` and the tray icon `tray` (each `None` when disabled or
    /// unavailable), the hints already given and the store that records them.
    pub fn new(
        notifier: Option<NotificationClient<N>>,
        tray: Option<T>,
        launcher: L,
        writer: W,
        settings: NotificationSettings,
        hints: Hints,
        hint_store: Box<dyn HintStore>,
    ) -> Self {
        Self {
            notifier,
            tray,
            launcher,
            writer,
            settings,
            hints,
            hint_store,
            notifier_starter: None,
            tray_starter: None,
            exit_wait: EXIT_WAIT,
            #[cfg(test)]
            after_select: None,
            settings_errors: Vec::new(),
            shown_record: None,
            click_token: Box::new(NoClickToken),
            timer: Box::new(crossbeam_channel::at),
        }
    }

    /// Runs `hook` on every event `select!` returns, before the loop checks the bus again: the one window a test
    /// cannot reach from outside the loop.
    #[cfg(test)]
    #[must_use]
    fn with_after_select(mut self, hook: impl FnMut(&Event) + Send + 'static) -> Self {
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

    /// Runs until the server connection ends, the server sends `WindowClosed` or the bus connection ends
    /// (`Inputs::bus_closed`; no `Detach`, so the server restarts the helper, and it wins over anything else
    /// that is ready); every other end first closes the notifications on screen and waits for the notification
    /// workers' calls (the current worker's and those of workers the settings retired), up to the exit wait;
    /// with neither a notifier nor a tray it sends `Detach` (a goodbye: the server will not restart the helper)
    /// and returns at once. `clock` is the monotonic time, `wall` the wall-clock time (a pause ends by it);
    /// `midnight` the next local midnight after a wall-clock time, for "Pause Notifications → Until Tomorrow".
    /// Never panics on bad input.
    pub fn run(
        self,
        out: Sender<ClientMsg>,
        inputs: Inputs,
        clock: &dyn Fn() -> Instant,
        wall: &dyn Fn() -> SystemTime,
        midnight: &dyn Fn(SystemTime) -> Option<SystemTime>,
    ) -> Ended {
        self.run_timed(out, inputs, clock, wall, midnight).0
    }

    /// As [`TrayService::run`], and also the deadline of the exit wait (the exit wait after the loop ended, so
    /// that what the caller waits for afterwards can share it).
    pub fn run_timed(
        self,
        out: Sender<ClientMsg>,
        inputs: Inputs,
        clock: &dyn Fn() -> Instant,
        wall: &dyn Fn() -> SystemTime,
        midnight: &dyn Fn(SystemTime) -> Option<SystemTime>,
    ) -> (Ended, Instant) {
        let notes = self
            .notifier
            .and_then(|c| started("notification", NoteWorker::start(c, 0)));
        let icon = self
            .tray
            .and_then(|t| started("tray", IconWorker::start(t)));
        if notes.is_none() && icon.is_none() {
            tracing::info!("neither notifications nor a tray icon: saying goodbye");
            let _ = out.send(ClientMsg::Detach);
            return (Ended::Goodbye, Instant::now() + self.exit_wait);
        }
        let start_notes = self.notifier_starter.map(|s| {
            Box::new(move |generation| {
                s.start()
                    .and_then(|c| started("notification", NoteWorker::start(c, generation)))
            }) as Box<dyn Fn(u64) -> Option<NoteWorker>>
        });
        let start_icon = self.tray_starter.map(|s| {
            Box::new(move || {
                s.start()
                    .and_then(|t| started("tray", IconWorker::start(t)))
            }) as Box<dyn Fn() -> Option<IconWorker>>
        });
        let mut policy = NotifyPolicy::new();
        // Until the server's capabilities are known, assume it renders markup: escaping for a server that does
        // not shows `&amp;`, while not escaping for one that does lets terminal output inject markup.
        policy.set_markup(true);
        let view = OverviewView::default();
        let actions = tray_model(&view, &MenuState::default()).1;
        let mut state = Loop {
            out,
            launcher: self.launcher,
            writer: self.writer,
            notes,
            icon,
            policy,
            notice: SettingsNotice::new(&self.settings_errors),
            settings: self.settings,
            hints: self.hints,
            hint_store: self.hint_store,
            view,
            model: None,
            actions,
            token: None,
            early: Early::default(),
            generation: 0,
            wall,
            midnight,
            exit_wait: self.exit_wait,
            retired: Vec::new(),
            start_notes,
            start_icon,
            shown_record: self.shown_record,
            click_token: self.click_token,
            timer: self.timer,
            hidden: false,
            #[cfg(test)]
            after_select: self.after_select,
        };
        state.serve(inputs, clock)
    }
}

/// `token` if it is a valid activation token by the protocol's rule, else `None`. The desktop's tokens were
/// checked by jetty-dbus already; this keeps an invalid one from the server and from a window's environment
/// whatever the source.
fn checked(token: Option<String>) -> Option<WireToken> {
    token.and_then(|t| {
        let len = t.len();
        WireToken::try_new(t)
            .inspect_err(|_| tracing::debug!(len, "dropping an invalid activation token"))
            .ok()
    })
}

/// The worker `r` started, or `None` (logged) when its thread could not start.
fn started<T>(what: &str, r: std::io::Result<T>) -> Option<T> {
    r.inspect_err(|e| tracing::warn!(error = %e, "could not start the {what} worker"))
        .ok()
}

/// The loop's state.
struct Loop<'a, L, W> {
    out: Sender<ClientMsg>,
    launcher: L,
    writer: W,
    notes: Option<NoteWorker>,
    icon: Option<IconWorker>,
    policy: NotifyPolicy,
    /// The settings-error notice.
    notice: SettingsNotice,
    settings: NotificationSettings,
    hints: Hints,
    hint_store: Box<dyn HintStore>,
    /// The last Overview.
    view: OverviewView,
    /// The last model given to the tray.
    model: Option<TrayModel>,
    /// What each menu id does.
    actions: MenuActions,
    /// The activation token of the last desktop event that asked the server for something, and when.
    token: Option<(String, Instant)>,
    early: Early,
    /// How many times the notification server has changed; a capabilities answer carries the number it was read
    /// for. (A show's answer carries the server that gave it instead: see `servers.rs`.)
    generation: u64,
    /// The wall clock: a pause ends at a wall-clock time, which keeps running while the machine sleeps.
    wall: &'a dyn Fn() -> SystemTime,
    /// The next local midnight after a wall-clock time.
    midnight: &'a dyn Fn(SystemTime) -> Option<SystemTime>,
    /// The longest the end of the loop waits for the notification workers.
    exit_wait: Duration,
    /// The workers the settings retired whose threads may still be making their last calls (the closes):
    /// [`Loop::serve`] waits for them at the end.
    retired: Vec<Retired>,
    /// Starts the notification worker in the given server generation (`None`: no starter, enabling live does
    /// nothing).
    start_notes: Option<Box<dyn Fn(u64) -> Option<NoteWorker>>>,
    /// Starts the tray worker.
    start_icon: Option<Box<dyn Fn() -> Option<IconWorker>>>,
    /// [`TrayService::with_shown_record`]'s record.
    shown_record: Option<ShownRecord>,
    /// [`TrayService::with_click_token`]'s maker.
    click_token: Box<dyn ClickToken>,
    /// [`TrayService::with_timer`]'s timer.
    timer: Timer,
    /// The user hid the icon from its menu: it gets no models until `follow` drops or starts one.
    hidden: bool,
    /// [`TrayService::with_after_select`]'s hook.
    #[cfg(test)]
    after_select: Option<AfterSelect>,
}

/// A hook on each event `select!` returns ([`TrayService::with_after_select`]; tests only).
#[cfg(test)]
type AfterSelect = Box<dyn FnMut(&Event) + Send>;

/// One thing the loop reacts to.
enum Event {
    Server(ServerMsg),
    Note(NotificationEvent),
    Tray(TrayEvent),
    Check(ServiceCheck),
    Done(NoteDone),
    /// A settings reload left these errors.
    SettingsErrors(Vec<SettingsError>),
    /// `([notifications] enabled, [tray] enabled)` changed.
    Enabled((bool, bool)),
    /// The pause timer fired; the loop's check has already ended a pause that is due.
    PauseEnds,
}

/// Whether the loop goes on.
#[derive(PartialEq, Eq)]
enum Next {
    Continue,
    Stop(Ended),
}

impl<L: Launcher, W: ConfigWriter> Loop<'_, L, W> {
    /// Runs the loop; unless the bus was lost, it then withdraws the notifications on screen and waits for the
    /// notification workers, the current one and those the settings retired, all within `exit_wait`. Returns
    /// why it ended and the deadline of that wait.
    fn serve(&mut self, inputs: Inputs, clock: &dyn Fn() -> Instant) -> (Ended, Instant) {
        let ended = self.serve_events(inputs, clock);
        let deadline = Instant::now() + self.exit_wait;
        if ended != Ended::BusLost {
            self.withdraw_notes(clock());
            for worker in self.retired.drain(..) {
                worker.finish(deadline.saturating_duration_since(Instant::now()));
            }
        }
        (ended, deadline)
    }

    /// What the loop listens to from the current notification worker: its results and its client's events.
    fn listening(&self) -> (Receiver<NoteDone>, Receiver<NotificationEvent>) {
        self.notes.as_ref().map_or_else(
            || (never(), never()),
            |w| (w.done.clone(), w.events.clone()),
        )
    }

    fn serve_events(&mut self, inputs: Inputs, clock: &dyn Fn() -> Instant) -> Ended {
        let Inputs {
            server,
            mut tray,
            mut settings,
            mut enabled,
            mut check,
            bus_closed,
            mut settings_errors,
        } = inputs;
        let (mut done, mut notes) = self.listening();
        // The pause's end the timer is armed for, and the timer (`never()` when unarmed).
        let (mut armed, mut wake) = (None, never());
        loop {
            // Whatever changed the pause since the last event (the menu, a resume), the timer follows it here.
            self.arm_pause_timer(&mut armed, &mut wake, clock);
            // First, whatever else is ready: a lost bus must reach the server as a failed exit, not as a goodbye.
            if bus_closed.try_recv() == Err(TryRecvError::Disconnected) {
                return Self::bus_lost();
            }
            let mut event = Some(select! {
                recv(bus_closed) -> _ => return Self::bus_lost(),
                recv(server) -> m => {
                    let Ok(m) = m else {
                        tracing::info!("the server connection ended");
                        return Ended::ServerGone;
                    };
                    Event::Server(m)
                },
                recv(notes) -> e => {
                    let Ok(e) = e else { notes = never(); continue; };
                    Event::Note(e)
                },
                recv(tray) -> e => {
                    let Ok(e) = e else { tray = never(); continue; };
                    Event::Tray(e)
                },
                recv(check) -> c => {
                    let Ok(c) = c else { check = never(); continue; };
                    Event::Check(c)
                },
                recv(done) -> d => {
                    let Ok(d) = d else { done = never(); continue; };
                    Event::Done(d)
                },
                recv(settings_errors) -> e => {
                    let Ok(e) = e else { settings_errors = never(); continue; };
                    Event::SettingsErrors(e)
                },
                recv(enabled) -> e => {
                    let Ok(e) = e else { enabled = never(); continue; };
                    Event::Enabled(e)
                },
                recv(wake) -> w => {
                    wake = never();
                    if w.is_err() { continue; }
                    armed = None;
                    Event::PauseEnds
                },
                recv(settings) -> s => {
                    match s {
                        Ok(s) => self.settings = s,
                        Err(_) => settings = never(),
                    }
                    continue;
                },
            });
            #[cfg(test)]
            if let (Some(hook), Some(e)) = (self.after_select.as_mut(), event.as_ref()) {
                hook(e);
            }
            if bus_closed.try_recv() == Err(TryRecvError::Disconnected) {
                return Self::bus_lost();
            }
            self.end_pause_if_due();
            // Whatever arrived before this event applies first: a settings reload, an enable change, and the
            // worker's results (an id the event may refer to).
            for s in settings.try_iter() {
                self.settings = s;
            }
            // So does a pending enable change: a notifier the user just turned on exists before the event that
            // needs it. Only the last value counts. An enable change is never handled before the check above: a
            // goodbye it says must not beat a lost bus.
            let taken = match event.take_if(|v| matches!(v, Event::Enabled(_))) {
                Some(Event::Enabled(e)) => Some(e),
                _ => None,
            };
            if let Some(e) = enabled.try_iter().last().or(taken) {
                // A worker result this iteration already took from its channel is applied before the change: it
                // is nowhere else once the loop stops, and the withdrawal below closes what it reports.
                if let Some(Event::Done(d)) = event.take_if(|v| matches!(v, Event::Done(_))) {
                    self.worker_done(d, clock());
                }
                if let Next::Stop(why) = self.follow(e, clock()) {
                    return why;
                }
                (done, notes) = self.listening();
            }
            let now = clock();
            if !matches!(event, Some(Event::Done(_))) {
                for d in done.try_iter().collect::<Vec<_>>() {
                    self.worker_done(d, now);
                }
            }
            if let Some(event) = event
                && let Next::Stop(why) = self.handle(event, now)
            {
                return why;
            }
        }
    }

    /// Arms the timer for the pause's end when that differs from `armed`, the deadline `wake` fires at; with no
    /// pause, `wake` is `never()`. The timer only returns a channel: the loop never blocks on it. A fired timer is
    /// forgotten (`armed` is `None`), so a pause still running arms it again; one gone without firing is not.
    fn arm_pause_timer(
        &self,
        armed: &mut Option<SystemTime>,
        wake: &mut Receiver<Instant>,
        clock: &dyn Fn() -> Instant,
    ) {
        let ends = self.policy.pause_ends();
        if ends != *armed {
            *armed = ends;
            *wake = ends.map_or_else(never, |end| {
                let left = end.duration_since((self.wall)()).unwrap_or(Duration::ZERO);
                (self.timer)(clock() + left.min(PAUSE_RECHECK))
            });
        }
    }

    fn bus_lost() -> Ended {
        tracing::warn!(
            "the session bus connection ended; exiting so the server restarts the helper"
        );
        Ended::BusLost
    }

    fn handle(&mut self, event: Event, now: Instant) -> Next {
        match event {
            Event::Server(m) => return self.server(m, now),
            Event::Note(e) => self.note(e, now),
            Event::Tray(TrayEvent::Activated { token }) => {
                self.ask(token, now, |activation_token| ClientMsg::ShowOverview {
                    activation_token,
                    request: OverviewRequest::Show,
                });
            }
            Event::Tray(TrayEvent::Menu { id, token }) => self.menu(id, token, now),
            Event::Check(c) => self.desktop_services(c),
            Event::Done(d) => self.worker_done(d, now),
            Event::SettingsErrors(errors) => self.settings_reloaded(&errors),
            // `Enabled` is taken out of the event before it is handled (`serve_events`); a `PauseEnds` wake only
            // brings the loop here, where the check after `select!` has ended a pause that is due.
            Event::Enabled(_) | Event::PauseEnds => {}
        }
        Next::Continue
    }

    fn server(&mut self, msg: ServerMsg, now: Instant) -> Next {
        match msg {
            ServerMsg::Overview(view) => {
                let actions = self.policy.on_view(&view, &self.settings, now);
                self.apply(actions);
                self.view = view;
                let actions = self.notice.on_overview(self.notice_conditions());
                self.apply_notice(actions);
                self.refresh_tray();
            }
            ServerMsg::TerminalNotification(n) => {
                let actions = self.policy.on_program(&n, &self.view, &self.settings, now);
                self.apply(actions);
            }
            ServerMsg::OpenWindow { workspace } => {
                let token = self.take_token(now);
                self.launch(Launch::AttachWorkspace(workspace), token);
            }
            ServerMsg::OpenOverview { request } => {
                let token = self.take_token(now);
                self.launch(Launch::Overview(request), token);
            }
            ServerMsg::WindowClosed => {
                tracing::info!("the server closed the tray's connection");
                return Next::Stop(Ended::ServerClosed);
            }
            // The handshake (`connect_tray`) takes `Welcome` and `Incompatible`; the rest are a window's, and the tray
            // shows none of them.
            ServerMsg::Welcome { .. }
            | ServerMsg::Incompatible { .. }
            | ServerMsg::Workspace(_)
            | ServerMsg::TermUpdate(_)
            | ServerMsg::SelectedText { .. }
            | ServerMsg::ClosedSessions(_)
            | ServerMsg::ForegroundBusy { .. }
            | ServerMsg::Notice { .. }
            | ServerMsg::TabDropOffered { .. }
            | ServerMsg::Workspaces(_)
            | ServerMsg::RepoOffer { .. }
            | ServerMsg::Activity { .. }
            | ServerMsg::ActivityOutput { .. }
            | ServerMsg::ConsentRequest(_)
            | ServerMsg::Raise { .. }
            | ServerMsg::OverviewRequest(_)
            | ServerMsg::Span { .. }
            | ServerMsg::SearchResult { .. }
            | ServerMsg::NeedsYou { .. }
            | ServerMsg::JettyMode { .. }
            | ServerMsg::SearchMatches { .. }
            | ServerMsg::HandedOff
            | ServerMsg::Link { .. }
            // An upgrade is told to windows only; the tray sees its server's connection end.
            | ServerMsg::Upgrading
            | ServerMsg::Relaunch { .. }
            | ServerMsg::UpgradeAborted { .. }
            // Nothing in the tray sends `Sync`.
            | ServerMsg::Synced { .. } => {}
        }
        Next::Continue
    }

    /// Sends the server the message `msg` builds around `token` (a click's: when the host gave none, the maker
    /// makes one, so this is only for click paths), and keeps the token for the window launch the
    /// server may ask for in reply (`OpenWindow`, `OpenOverview`).
    fn ask(
        &mut self,
        token: Option<String>,
        now: Instant,
        msg: impl FnOnce(Option<WireToken>) -> ClientMsg,
    ) {
        let token = checked(self.click_token_for(token));
        self.token = token.as_ref().map(|t| (t.as_str().to_owned(), now));
        let _ = self.out.send(msg(token));
    }

    /// The token for a click: the host's, if this display can use it, else one the [`ClickToken`] makes.
    fn click_token_for(&self, host: Option<String>) -> Option<String> {
        host.filter(|t| self.click_token.serves(t))
            .or_else(|| self.click_token.mint())
    }

    /// The kept token, if it is at most [`TOKEN_KEEP`] old; it is used once.
    fn take_token(&mut self, now: Instant) -> Option<String> {
        self.token
            .take()
            .filter(|(_, at)| now.saturating_duration_since(*at) <= TOKEN_KEEP)
            .map(|(t, _)| t)
    }

    fn launch(&self, what: Launch, token: Option<String>) {
        if let Err(e) = self
            .launcher
            .launch(what, checked(token).map(WireToken::into_string))
        {
            tracing::warn!(error = %e, "could not open a window");
        }
    }
}

#[cfg(test)]
mod tests;
