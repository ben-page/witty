//! Exercise the real starters on an in-process bus. Both subscribe before
//! startup succeeds, so a single refused `AddMatch` fails just the first attempt.

use std::time::Duration;

use crossbeam_channel::{RecvTimeoutError, unbounded};
use witty_dbus::testing::FakeBus;
use witty_dbus::{Message, Reply, Signature, Value, name_has_owner};
use witty_tray::{NotificationEvent, Starter, TrayEvent};

use super::{NotifierStarter, TrayStarter};

const WAIT: Duration = Duration::from_secs(5);

fn on_bus<T>(bus: &FakeBus, starter: &impl Starter<T>, exercise: impl FnMut(&T)) {
    let log = tempfile::NamedTempFile::new().unwrap();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .with_ansi(false)
        .with_writer(log.reopen().unwrap())
        .finish();
    bus.refuse_next_match();
    tracing::subscriber::with_default(subscriber, || {
        witty_tray::conformance::starter(starter, exercise);
    });
    let log = std::fs::read_to_string(log.path()).unwrap();
    assert!(
        log.lines()
            .any(|line| line.contains("WARN") && line.contains("AddMatch")),
        "{log}"
    );
}

#[test]
fn the_tray_meets_the_starter_contract() {
    let bus = FakeBus::new();
    let watcher = bus.peer("org.kde.StatusNotifierWatcher");
    let (registered, registrations) = unbounded();
    watcher.handle("/StatusNotifierWatcher", move |m| {
        registered.send(m.clone()).unwrap();
        Reply::empty()
    });
    let (events, clicks) = unbounded();
    let starter = TrayStarter {
        bus: bus.connect(),
        events,
    };
    let mut names = Vec::new();
    on_bus(&bus, &starter, |_| {
        let call = registrations.recv_timeout(WAIT).unwrap();
        assert_eq!(call.member.as_deref(), Some("RegisterStatusNotifierItem"));
        let [Value::Str(item)] = &call.body[..] else {
            panic!("missing tray registration name");
        };
        names.push(item.clone());
        let mut activate = Message::method_call("/StatusNotifierItem", "Activate");
        activate.destination = Some(item.clone());
        activate.interface = Some("org.kde.StatusNotifierItem".into());
        activate.signature = Signature::parse("ii").unwrap();
        activate.body = vec![Value::I32(10), Value::I32(20)];
        watcher.connection().call(activate, WAIT).unwrap();
        assert_eq!(
            clicks.recv_timeout(WAIT).unwrap(),
            TrayEvent::Activated { token: None }
        );
    });
    // A round trip on the same connection follows the last item's ReleaseName.
    assert_eq!(names.len(), 2);
    for name in names {
        assert!(!name_has_owner(&starter.bus, &name).unwrap());
    }
}

#[test]
fn the_notifier_meets_the_starter_contract() {
    let bus = FakeBus::new();
    let server = bus.peer("org.freedesktop.Notifications");
    let starter = NotifierStarter {
        bus: bus.connect(),
        record: None,
    };
    let mut streams = Vec::new();
    on_bus(&bus, &starter, |client| {
        assert_eq!(
            client.owner.as_deref(),
            Some(server.connection().unique_name())
        );
        let id = if streams.is_empty() { 81 } else { 82 };
        server
            .emit(
                "/org/freedesktop/Notifications",
                server.name(),
                "NotificationClosed",
                "uu",
                vec![Value::U32(id), Value::U32(2)],
            )
            .unwrap();
        assert_eq!(
            client.events.recv_timeout(WAIT).unwrap(),
            NotificationEvent::Closed { id }
        );
        streams.push(client.events.clone());
    });
    assert_eq!(streams.len(), 2);
    assert!(!streams[0].same_channel(&streams[1]));
    for retired in streams {
        assert_eq!(
            retired.recv_timeout(WAIT),
            Err(RecvTimeoutError::Disconnected)
        );
    }
}
