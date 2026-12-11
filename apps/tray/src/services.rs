//! The desktop services the helper runs on the session bus: the tray item and the notification client (and their
//! starters for when the settings file turns one on), the record of the notifications on screen, the
//! desktop-services check, and the next midnight the service loop waits for.

use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Sender, bounded};
use jetty_dbus::{AppIdentity, Connection, Notifications};
use jetty_protocol::OverviewView;
use jetty_tray::{
    FileShown, MaybeRecording, MenuState, NotificationClient, ProcessKey, ServiceCheck,
    ShownRecord, SniTray, Starter, TrayEvent, check_services, tray_model,
};

use crate::icons::icon_pixmaps;

/// How long after start the desktop services are checked (a panel or notification daemon started with the
/// session may come up after the helper).
const CHECK_DELAY: Duration = Duration::from_secs(3);
/// The most desktop events (a notification client's, the tray item's) waiting for the service loop.
pub(crate) const EVENT_QUEUE: usize = 256;

/// Who the helper is on the desktop: the installed icon notifications carry, the desktop entry (`jetty.desktop`),
/// and the label of a notification's click.
fn identity() -> AppIdentity {
    AppIdentity {
        name: "Jetty".into(),
        notification_icon: "jetty".into(),
        desktop_entry: "jetty".into(),
        item_id: "jetty".into(),
        item_title: "Jetty".into(),
        click_label: "Show".into(),
    }
}

/// The next local midnight as an `Instant`.
pub(crate) fn next_midnight() -> Option<Instant> {
    let now = SystemTime::now();
    let at = jetty_platform::next_local_midnight(now)?;
    Some(Instant::now() + at.duration_since(now).ok()?)
}

/// The tray item, started with the empty menu and the icons; `None` (logged) when it cannot start.
pub(crate) fn start_tray(bus: &Connection, events: Sender<TrayEvent>) -> Option<SniTray> {
    let model = tray_model(&OverviewView::default(), &MenuState::default()).0;
    SniTray::start(bus, &identity(), &icon_pixmaps(), model, events)
        .inspect_err(|e| tracing::warn!(error = %e, "could not start the tray icon"))
        .ok()
}

/// The notifier a client shows through: the bus's, or the bus's keeping the record of what is on screen (none
/// when the record could not be placed).
type TrayNotifier = MaybeRecording<Notifications>;

/// A notification client on `bus` with its own events channel; `None` (logged) when it cannot start. Its shows
/// are kept in `record`, if there is one.
pub(crate) fn notification_client(
    bus: &Connection,
    record: Option<&ShownRecord>,
) -> Option<NotificationClient<TrayNotifier>> {
    let (events_tx, events) = bounded(EVENT_QUEUE);
    Notifications::new(bus, &identity(), events_tx)
        .inspect_err(|e| tracing::warn!(error = %e, "could not start notifications"))
        .ok()
        .map(|notifier| {
            NotificationClient::new(notifier, events)
                .map_notifier(|notifier| MaybeRecording::new(notifier, record))
        })
}

/// The record of the notifications on screen, kept in the runtime folder: it ends with the login session, as the
/// bus names and ids it holds do (a unique bus name is reused in the next session). One file per helper process,
/// named by its pid and start time. `None` (logged once) when the folder or this process's identity is
/// unavailable: the helper then runs without a record.
pub(crate) fn shown_record() -> Option<ShownRecord> {
    let dir = jetty_platform::runtime_dir()
        .inspect_err(|e| {
            tracing::warn!(error = %e, "no runtime folder: notifications left on screen by a crash will not be closed");
        })
        .ok()?;
    let Some(me) = process_key(std::process::id()) else {
        tracing::warn!(
            "this process's identity is unreadable: notifications left on screen by a crash will not be closed"
        );
        return None;
    };
    let alive = |k: ProcessKey| process_key(k.pid) == Some(k);
    Some(ShownRecord::new(Box::new(FileShown::new(
        dir.join("tray-notifications.d"),
        me,
        alive,
    ))))
}

/// The running process `pid`, with when it started; `None` when it is gone.
fn process_key(pid: u32) -> Option<ProcessKey> {
    jetty_platform::proc_identity(pid).map(|p| ProcessKey {
        pid,
        started: p.start_ticks,
    })
}

/// Starts a notification client on the session bus when the settings file turns notifications on.
pub(crate) struct NotifierStarter {
    pub(crate) bus: Connection,
    pub(crate) record: Option<ShownRecord>,
}

impl Starter<NotificationClient<TrayNotifier>> for NotifierStarter {
    fn start(&self) -> Option<NotificationClient<TrayNotifier>> {
        notification_client(&self.bus, self.record.as_ref())
    }
}

/// Starts the tray icon on the session bus when the settings file turns it on.
pub(crate) struct TrayStarter {
    pub(crate) bus: Connection,
    pub(crate) events: Sender<TrayEvent>,
}

impl Starter<SniTray> for TrayStarter {
    fn start(&self) -> Option<SniTray> {
        start_tray(&self.bus, self.events.clone())
    }
}

/// Sends the desktop-services check once, [`CHECK_DELAY`] after start, from its own thread.
pub(crate) fn schedule_check(bus: Connection, check: Sender<ServiceCheck>) {
    let spawned = thread::Builder::new()
        .name("jetty-tray-check".into())
        .spawn(move || {
            thread::sleep(CHECK_DELAY);
            let _ = check.send(check_services(&bus));
        });
    if let Err(e) = spawned {
        tracing::warn!(error = %e, "could not start the desktop-services check");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_key_names_a_running_process_only() {
        let me = process_key(std::process::id()).expect("this process is running");
        assert_eq!(process_key(me.pid), Some(me), "the same process each time");
        // A child that has ended and been reaped is gone.
        let mut child = std::process::Command::new("true").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        assert_eq!(process_key(pid), None);
        // A key whose start does not match is another process: the pid was reused.
        let reused = ProcessKey {
            started: me.started + 1,
            ..me
        };
        assert_ne!(process_key(reused.pid), Some(reused));
    }

    #[test]
    fn the_identity_is_jettys() {
        assert_eq!(
            identity(),
            AppIdentity {
                name: "Jetty".into(),
                notification_icon: "jetty".into(),
                desktop_entry: "jetty".into(),
                item_id: "jetty".into(),
                item_title: "Jetty".into(),
                click_label: "Show".into(),
            },
            "the names the installed icons, desktop entry and earlier releases use"
        );
    }
}
