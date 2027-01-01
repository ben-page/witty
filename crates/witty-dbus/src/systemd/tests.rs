//! systemd's calls against a fake systemd on the in-process bus. What goes on the wire is written out here, not
//! taken from the module's constants.

use std::time::{Duration, Instant};

use super::*;
use crate::testing::{FakeBus, FakePeer};
use crate::{Message, MessageType, Reply, Signature, Value};

const WAIT: Duration = Duration::from_secs(5);
const SYSTEMD: &str = "org.freedesktop.systemd1";
const OBJECT: &str = "/org/freedesktop/systemd1";
const UNIT_OBJECT: &str = "/org/freedesktop/systemd1/unit/app_2dterm_2escope";

/// A systemd owning its bus name, whose manager object answers with `handler`.
fn fake_systemd(
    bus: &FakeBus,
    handler: impl FnMut(&Message) -> Reply + Send + 'static,
) -> FakePeer {
    let peer = bus.peer(SYSTEMD);
    peer.handle(OBJECT, handler);
    peer
}

/// The reply to `StartTransientUnit`: the job's path.
fn job() -> Reply {
    Reply::Ok(
        Signature::fixed("o"),
        vec![Value::Path("/org/freedesktop/systemd1/job/1".into())],
    )
}

fn refusal() -> Reply {
    Reply::Error(
        "org.freedesktop.DBus.Error.PropertyReadOnly".into(),
        "Cannot set property OOMPolicy, or unknown property.".into(),
    )
}

/// The method calls the bus routed to systemd.
fn calls_to_systemd(bus: &FakeBus) -> Vec<Message> {
    bus.log()
        .into_iter()
        .filter(|m| m.kind == MessageType::MethodCall && m.destination.as_deref() == Some(SYSTEMD))
        .collect()
}

fn text(s: &str) -> Value {
    Value::Str(s.to_owned())
}

fn strings(items: &[&str]) -> Value {
    Value::Array(
        Signature::fixed("s"),
        items.iter().map(|s| text(s)).collect(),
    )
}

fn property(name: &str, value: Value) -> Value {
    Value::Struct(vec![text(name), Value::Variant(Box::new(value))])
}

/// The names of the properties a `StartTransientUnit` call carries, in order.
fn property_names(call: &Message) -> Vec<String> {
    let Some(Value::Array(_, properties)) = call.body.get(2) else {
        panic!("no properties in {call:?}");
    };
    properties
        .iter()
        .map(|p| match p {
            Value::Struct(fields) => match fields.first() {
                Some(Value::Str(name)) => name.clone(),
                other => panic!("no property name: {other:?}"),
            },
            other => panic!("not a property: {other:?}"),
        })
        .collect()
}

fn request(part_of: &[String]) -> ScopeRequest<'_> {
    ScopeRequest {
        name: "app-term.scope",
        description: "A terminal",
        pid: 4321,
        part_of,
    }
}

#[test]
fn a_scope_is_asked_for_with_its_properties() {
    let bus = FakeBus::new();
    let _systemd = fake_systemd(&bus, |_| job());
    let c = bus.connect();
    let part_of = ["graphical-session.target".to_owned()];
    start_scope(&c, &request(&part_of), WAIT).unwrap();

    let calls = calls_to_systemd(&bus);
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.path.as_deref(), Some(OBJECT));
    assert_eq!(
        call.interface.as_deref(),
        Some("org.freedesktop.systemd1.Manager")
    );
    assert_eq!(call.member.as_deref(), Some("StartTransientUnit"));
    assert_eq!(call.signature.as_str(), "ssa(sv)a(sa(sv))");
    assert_eq!(
        call.body,
        [
            text("app-term.scope"),
            text("fail"),
            Value::Array(
                Signature::fixed("(sv)"),
                vec![
                    property(
                        "PIDs",
                        Value::Array(Signature::fixed("u"), vec![Value::U32(4321)])
                    ),
                    property("Description", text("A terminal")),
                    property("CollectMode", text("inactive-or-failed")),
                    property("TimeoutStopUSec", Value::U64(10_000_000)),
                    property("OOMPolicy", text("continue")),
                    property("PartOf", strings(&["graphical-session.target"])),
                ]
            ),
            Value::Array(Signature::fixed("(sa(sv))"), vec![]),
        ]
    );
}

#[test]
fn an_empty_part_of_is_left_out() {
    let bus = FakeBus::new();
    let _systemd = fake_systemd(&bus, |_| job());
    let c = bus.connect();
    start_scope(&c, &request(&[]), WAIT).unwrap();
    assert_eq!(
        property_names(&calls_to_systemd(&bus)[0]),
        [
            "PIDs",
            "Description",
            "CollectMode",
            "TimeoutStopUSec",
            "OOMPolicy"
        ]
    );
}

#[test]
fn a_refused_policy_is_tried_once_without_it() {
    let bus = FakeBus::new();
    let _systemd = fake_systemd(&bus, |m| {
        if property_names(m).iter().any(|n| n == "OOMPolicy") {
            refusal()
        } else {
            job()
        }
    });
    let c = bus.connect();
    let part_of = ["graphical-session.target".to_owned()];
    start_scope(&c, &request(&part_of), WAIT).unwrap();

    let calls = calls_to_systemd(&bus);
    assert_eq!(calls.len(), 2);
    assert_eq!(
        property_names(&calls[1]),
        [
            "PIDs",
            "Description",
            "CollectMode",
            "TimeoutStopUSec",
            "PartOf"
        ]
    );
}

#[test]
fn a_second_refusal_is_the_error() {
    let bus = FakeBus::new();
    let _systemd = fake_systemd(&bus, |_| refusal());
    let c = bus.connect();
    let started = start_scope(&c, &request(&[]), WAIT);
    assert!(
        matches!(&started, Err(DbusError::Remote { name, .. })
            if name == "org.freedesktop.DBus.Error.PropertyReadOnly"),
        "{started:?}"
    );
    assert_eq!(calls_to_systemd(&bus).len(), 2);
}

#[test]
fn both_tries_share_one_timeout() {
    let bus = FakeBus::new();
    let limit = Duration::from_secs(2);
    let mut asked = 0;
    let _systemd = fake_systemd(&bus, move |_| {
        asked += 1;
        if asked > 1 {
            return Reply::Ignore;
        }
        std::thread::sleep(Duration::from_millis(1500));
        refusal()
    });
    let c = bus.connect();
    let started = Instant::now();
    let asked_for = start_scope(&c, &request(&[]), limit);
    let took = started.elapsed();
    assert!(
        matches!(asked_for, Err(DbusError::Timeout(_))),
        "{asked_for:?}"
    );
    // A timeout of its own for the second try would end at 3.5 s or later.
    assert!(
        took < limit + Duration::from_secs(1),
        "gave up after {took:?}"
    );
}

/// The reply to `GetUnitByPID`.
fn unit_object() -> Reply {
    Reply::Ok(Signature::fixed("o"), vec![Value::Path(UNIT_OBJECT.into())])
}

/// The reply to a property's `Get`: a list of units.
fn units(names: &[&str]) -> Reply {
    Reply::Ok(
        Signature::fixed("v"),
        vec![Value::Variant(Box::new(strings(names)))],
    )
}

/// The property a `Get` asks for.
fn asked_for(get: &Message) -> &str {
    match get.body.get(1) {
        Some(Value::Str(name)) => name,
        other => panic!("no property name: {other:?}"),
    }
}

#[test]
fn what_a_unit_stops_with_is_read_from_its_object() {
    let bus = FakeBus::new();
    let systemd = fake_systemd(&bus, |_| unit_object());
    systemd.handle(UNIT_OBJECT, |get| match asked_for(get) {
        "PartOf" => units(&["graphical-session.target", "a.target"]),
        "BindsTo" => units(&["wayland-session@a.target", "graphical-session.target"]),
        other => panic!("asked for {other}"),
    });
    let c = bus.connect();
    assert_eq!(
        unit_stops_with(&c, 4321, WAIT).unwrap(),
        [
            "graphical-session.target",
            "a.target",
            "wayland-session@a.target"
        ]
    );

    let calls = calls_to_systemd(&bus);
    let [find, gets @ ..] = calls.as_slice() else {
        panic!("no calls");
    };
    assert_eq!(find.path.as_deref(), Some(OBJECT));
    assert_eq!(
        find.interface.as_deref(),
        Some("org.freedesktop.systemd1.Manager")
    );
    assert_eq!(find.member.as_deref(), Some("GetUnitByPID"));
    assert_eq!(find.signature.as_str(), "u");
    assert_eq!(find.body, [Value::U32(4321)]);
    assert_eq!(gets.len(), 2);
    for (get, name) in gets.iter().zip(["PartOf", "BindsTo"]) {
        assert_eq!(get.path.as_deref(), Some(UNIT_OBJECT));
        assert_eq!(
            get.interface.as_deref(),
            Some("org.freedesktop.DBus.Properties")
        );
        assert_eq!(get.member.as_deref(), Some("Get"));
        assert_eq!(get.signature.as_str(), "ss");
        assert_eq!(
            get.body,
            [text("org.freedesktop.systemd1.Unit"), text(name)]
        );
    }
}

/// What a unit tied to nothing stops with, by its name. `target` is the state of `graphical-session.target`, `None`
/// when it is not loaded. Also how many calls that took.
fn untied(id: &'static str, target: Option<&'static str>) -> (Vec<String>, usize) {
    const TARGET_OBJECT: &str = "/org/freedesktop/systemd1/unit/graphical_2dsession_2etarget";
    let bus = FakeBus::new();
    let systemd = fake_systemd(&bus, move |call| match call.member.as_deref() {
        Some("GetUnitByPID") => unit_object(),
        Some("GetUnit") => {
            assert_eq!(call.body, [text("graphical-session.target")]);
            if target.is_none() {
                return Reply::Error(
                    "org.freedesktop.systemd1.NoSuchUnit".into(),
                    "Unit graphical-session.target not loaded.".into(),
                );
            }
            Reply::Ok(
                Signature::fixed("o"),
                vec![Value::Path(TARGET_OBJECT.into())],
            )
        }
        other => panic!("called {other:?}"),
    });
    let word = |s: &str| {
        Reply::Ok(
            Signature::fixed("v"),
            vec![Value::Variant(Box::new(text(s)))],
        )
    };
    systemd.handle(UNIT_OBJECT, move |get| match asked_for(get) {
        "PartOf" | "BindsTo" => units(&[]),
        "Id" => word(id),
        other => panic!("asked for {other}"),
    });
    systemd.handle(TARGET_OBJECT, move |get| {
        assert_eq!(asked_for(get), "ActiveState");
        word(target.expect("loaded"))
    });
    let c = bus.connect();
    let units = unit_stops_with(&c, 4321, WAIT).unwrap();
    (units, calls_to_systemd(&bus).len())
}

#[test]
fn a_program_the_compositor_started_stops_with_the_graphical_session() {
    for id in [
        "app-niri-witty-4321.scope",
        "niri-spawn-4321.scope",
        "app-org.example.Files-77.scope",
    ] {
        let (units, _) = untied(id, Some("active"));
        assert_eq!(units, ["graphical-session.target"], "{id}");
        // The compositor runs on a text console, or the session has ended.
        for target in [None, Some("inactive"), Some("deactivating")] {
            assert!(untied(id, target).0.is_empty(), "{id}, {target:?}");
        }
    }
}

/// The user can be at the desktop, over ssh and have services that linger, all at once.
#[test]
fn nothing_else_is_tied_to_a_graphical_session_that_runs() {
    for id in [
        // A login on a text console or over ssh. Such a process asks for no scope either.
        "session-4.scope",
        // By hand over ssh: `systemd-run --user --scope`, with a name and without.
        "run-r0123456789abcdef.scope",
        "notes.scope",
        // tmux gives each pane a scope, whoever is attached.
        "tmux-spawn-0b0c1d2e-0000-4000-8000-000000000000.scope",
        // Services of the user's own, which can linger.
        "witty.service",
        "app-org.example.Sync.service",
        "app-org.example.Sync@77.service",
        // A server's own scope, started from one of these.
        "witty-server-0123456789abcdef.scope",
    ] {
        let (units, calls) = untied(id, Some("active"));
        assert!(units.is_empty(), "{id}: {units:?}");
        assert_eq!(calls, 4, "{id}: the target was not asked about");
    }
}

/// A scope that could outlive logout is not asked for.
#[test]
fn a_session_that_cannot_be_read_is_the_error() {
    let bus = FakeBus::new();
    let systemd = fake_systemd(&bus, |call| match call.member.as_deref() {
        Some("GetUnitByPID") => unit_object(),
        _ => refusal(),
    });
    systemd.handle(UNIT_OBJECT, |get| match asked_for(get) {
        "Id" => Reply::Ok(
            Signature::fixed("v"),
            vec![Value::Variant(Box::new(text("app-niri-witty-1.scope")))],
        ),
        _ => units(&[]),
    });
    let c = bus.connect();
    let read = unit_stops_with(&c, 4321, WAIT);
    assert!(matches!(read, Err(DbusError::Remote { .. })), "{read:?}");
}

/// Half of the answer would pass for all of it.
#[test]
fn either_property_refused_is_the_error() {
    for refused in ["PartOf", "BindsTo"] {
        let bus = FakeBus::new();
        let systemd = fake_systemd(&bus, |_| unit_object());
        systemd.handle(UNIT_OBJECT, move |get| {
            if asked_for(get) == refused {
                refusal()
            } else {
                units(&["graphical-session.target"])
            }
        });
        let c = bus.connect();
        let read = unit_stops_with(&c, 4321, WAIT);
        assert!(
            matches!(read, Err(DbusError::Remote { .. })),
            "{refused} refused: {read:?}"
        );
    }
}

#[test]
fn the_calls_for_what_a_unit_stops_with_share_one_timeout() {
    let bus = FakeBus::new();
    let limit = Duration::from_secs(2);
    let slow = Duration::from_millis(800);
    let systemd = fake_systemd(&bus, move |_| {
        std::thread::sleep(slow);
        unit_object()
    });
    systemd.handle(UNIT_OBJECT, move |get| {
        if asked_for(get) == "BindsTo" {
            return Reply::Ignore;
        }
        std::thread::sleep(slow);
        units(&["graphical-session.target"])
    });
    let c = bus.connect();
    let started = Instant::now();
    let read = unit_stops_with(&c, 4321, limit);
    let took = started.elapsed();
    assert!(matches!(read, Err(DbusError::Timeout(_))), "{read:?}");
    assert_eq!(calls_to_systemd(&bus).len(), 3, "the last call was made");
    // A timeout of its own for the last call would end at 3.6 s or later.
    assert!(
        took < limit + Duration::from_secs(1),
        "gave up after {took:?}"
    );
}

#[test]
fn pid_on_bus_is_the_buss_answer() {
    let bus = FakeBus::new();
    let c = bus.connect();
    assert_eq!(pid_on_bus(&c, WAIT).unwrap(), std::process::id());
    let asked = bus
        .log()
        .into_iter()
        .find(|m| m.member.as_deref() == Some("GetConnectionUnixProcessID"))
        .expect("the bus was asked");
    assert_eq!(asked.destination.as_deref(), Some("org.freedesktop.DBus"));
    assert_eq!(asked.body, [text(c.unique_name())]);

    bus.set_connection_pid(7);
    assert_eq!(pid_on_bus(&c, WAIT).unwrap(), 7);
}
