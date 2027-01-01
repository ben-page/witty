//! The desktop-services check: is there a tray host and a notification service, and what to tell the user when
//! one is missing (once ever). Both can come and go while the helper runs, so the check is made again when the bus
//! says that one may have ([`follow_services`]).

use crossbeam_channel::{Receiver, Sender, select};
use witty_dbus::{
    Connection, DbusError, notification_server_changes, notification_server_present,
    tray_host_changes, tray_host_present,
};

use crate::Hints;

/// What the hint says when no tray host was found.
const TRAY_HINT: &str = "No system tray was found, so Witty shows no tray icon. On GNOME, install the \
AppIndicator extension; on a tiling window manager, use a bar with a tray, such as waybar. Workspace → Open Overview \
(Ctrl+Shift+O) reaches everything the tray does.";
/// What the hint says when no notification service was found.
const NOTIFICATIONS_HINT: &str = "No notification service was found, so Witty shows no desktop notifications. \
Install one, such as mako or dunst.";

/// Which desktop services are present.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServiceCheck {
    /// A `StatusNotifierWatcher` runs and a host (a panel showing tray items) has registered with it.
    pub tray_host: bool,
    /// A notification service owns its name, or the bus can start one on demand.
    pub notification_service: bool,
}

/// The hint for what `check` found missing, leaving out what the user was already `told`; `None` when there is
/// nothing new to say.
pub fn hint_for(check: ServiceCheck, told: Hints) -> Option<String> {
    let parts: Vec<&str> = [
        (!check.tray_host && !told.told_tray).then_some(TRAY_HINT),
        (!check.notification_service && !told.told_notifications).then_some(NOTIFICATIONS_HINT),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// Checks the session bus: a notification service is present when one owns its name or the bus can start one
/// on demand ([`notification_server_present`]); a tray host is present when a `StatusNotifierWatcher` says a host
/// has registered with it ([`tray_host_present`]). A failed call counts as absent, but `None` when it failed because
/// the connection ended, which says nothing about the services. Blocks for its bus calls (up to 5 s each against a
/// hung peer).
fn check_services(c: &Connection) -> Option<ServiceCheck> {
    let present = |what: &str, answer: Result<bool, DbusError>| match answer {
        Ok(present) => Some(present),
        Err(DbusError::Disconnected) => None,
        Err(e) => {
            tracing::debug!(error = %e, "the {what} check failed");
            Some(false)
        }
    };
    Some(ServiceCheck {
        tray_host: present("tray host", tray_host_present(c))?,
        notification_service: present("notification service", notification_server_present(c))?,
    })
}

/// Sends the check of the session bus to `found`, and another whenever its result changes, until the connection ends
/// or nobody listens to `found`. Blocks: it is a thread's work. It waits for the bus's signals and never polls.
pub fn follow_services(c: &Connection, found: &Sender<ServiceCheck>) {
    // Watched before the first check, so nothing that comes in between is missed.
    let watched = watch(c).inspect_err(
        |e| tracing::warn!(error = %e, "cannot watch for a tray or a notification service"),
    );
    let Some(mut last) = check_services(c) else {
        return;
    };
    if found.send(last).is_err() {
        return;
    }
    let Ok((tray, notifications)) = watched else {
        return;
    };
    loop {
        let woken = select! {
            recv(tray) -> woken => woken,
            recv(notifications) -> woken => woken,
        };
        if woken.is_err() {
            return;
        }
        let Some(now) = check_services(c) else {
            return;
        };
        if now != last {
            tracing::info!(?now, "the desktop services changed");
            if found.send(now).is_err() {
                return;
            }
            last = now;
        }
    }
}

/// When to look for a tray host and for a notification service again.
fn watch(c: &Connection) -> Result<(Receiver<()>, Receiver<()>), DbusError> {
    Ok((tray_host_changes(c)?, notification_server_changes(c)?))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::thread;
    use std::time::Duration;

    use super::*;
    use crossbeam_channel::unbounded;
    use witty_dbus::testing::{FakeBus, FakePeer};
    use witty_dbus::{Message, Properties, Reply, Value, request_name};

    const WAIT: Duration = Duration::from_secs(5);
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    const WATCHER_PATH: &str = "/StatusNotifierWatcher";

    /// A watcher, ready before it takes its name, whose host-registered property is `host`.
    fn watcher(bus: &FakeBus, host: bool) -> Connection {
        let c = bus.connect();
        set_host(&c, host);
        request_name(&c, WATCHER).unwrap();
        c
    }

    /// Makes `host` the host-registered property of the watcher on `c`.
    fn set_host(c: &Connection, host: bool) {
        let mut props = Properties::new();
        props.set(WATCHER, "IsStatusNotifierHostRegistered", Value::Bool(host));
        c.unexport(WATCHER_PATH);
        c.export(
            WATCHER_PATH,
            Box::new(move |m: &Message| {
                props.answer(m).unwrap_or_else(|| Reply::unknown_method(m))
            }),
        )
        .unwrap();
    }

    /// A tray that is turned on while the helper runs is found, and so is its end (#875).
    #[test]
    fn a_tray_that_comes_and_goes_is_reported_each_time() {
        let bus = FakeBus::new();
        let _notifications: FakePeer = bus.peer("org.freedesktop.Notifications");
        let c = bus.connect();
        let (tx, found) = unbounded();
        let follower = {
            let c = c.clone();
            thread::spawn(move || follow_services(&c, &tx))
        };
        let next = || found.recv_timeout(WAIT).unwrap();
        assert_eq!(next(), check(false, true));
        // GNOME's extension is a watcher that always has a host.
        let first = watcher(&bus, true);
        assert_eq!(next(), check(true, true));
        first.close();
        // The bus has released the name by then, so the next watcher can take it.
        assert_eq!(next(), check(false, true));
        // A watcher of its own, whose host comes later and leaves before it.
        let second = watcher(&bus, false);
        for host in [true, false] {
            set_host(&second, host);
            let member = if host {
                "StatusNotifierHostRegistered"
            } else {
                "StatusNotifierHostUnregistered"
            };
            second
                .emit(WATCHER_PATH, WATCHER, member, "", Vec::new())
                .unwrap();
            assert_eq!(next(), check(host, true));
        }
        // It ends with the connection, having sent nothing that was no change.
        c.close();
        follower.join().unwrap();
        assert!(found.try_recv().is_err());
    }

    #[test]
    fn a_notification_service_that_starts_later_is_reported() {
        let bus = FakeBus::new();
        let c = bus.connect();
        let (tx, found) = unbounded();
        thread::spawn(move || follow_services(&c, &tx));
        assert_eq!(found.recv_timeout(WAIT).unwrap(), check(false, false));
        let _server = bus.peer("org.freedesktop.Notifications");
        assert_eq!(found.recv_timeout(WAIT).unwrap(), check(false, true));
    }

    fn check(tray_host: bool, notification_service: bool) -> ServiceCheck {
        ServiceCheck {
            tray_host,
            notification_service,
        }
    }

    fn told(tray: bool, notifications: bool) -> Hints {
        Hints {
            told_tray: tray,
            told_notifications: notifications,
        }
    }

    #[test]
    fn hints_name_only_what_is_missing_and_untold() {
        assert_eq!(hint_for(check(true, true), told(false, false)), None);
        assert_eq!(
            hint_for(check(false, true), told(false, false)).as_deref(),
            Some(TRAY_HINT)
        );
        assert_eq!(
            hint_for(check(true, false), told(false, false)).as_deref(),
            Some(NOTIFICATIONS_HINT)
        );
        assert_eq!(
            hint_for(check(false, false), told(false, false)),
            Some(format!("{TRAY_HINT} {NOTIFICATIONS_HINT}"))
        );
        assert_eq!(
            hint_for(check(false, false), told(true, false)).as_deref(),
            Some(NOTIFICATIONS_HINT)
        );
        assert_eq!(hint_for(check(false, false), told(true, true)), None);
        let both = hint_for(check(false, false), told(false, false)).unwrap();
        assert!(
            both.len() <= witty_protocol::MAX_DESKTOP_HINT,
            "fits the wire cap"
        );
        for name in ["AppIndicator", "waybar", "mako", "dunst"] {
            assert!(both.contains(name), "the hint names {name}");
        }
    }

    #[test]
    fn nothing_on_the_bus_is_nothing_present() {
        let bus = FakeBus::new();
        let c = bus.connect();
        assert_eq!(check_services(&c), Some(check(false, false)));
        c.close();
        assert_eq!(check_services(&c), None, "a lost bus says nothing");
    }
}
