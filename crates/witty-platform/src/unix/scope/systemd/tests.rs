//! [`SystemdScopes`] against a fake systemd on the in-process bus, a `/proc` of its own and a clock the test moves.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use witty_dbus::testing::{FakeBus, FakePeer};
use witty_dbus::{Message, Reply, Signature, Value};

use super::*;

const SYSTEMD: &str = "org.freedesktop.systemd1";
const MANAGER_OBJECT: &str = "/org/freedesktop/systemd1";
const UNIT_OBJECT: &str = "/org/freedesktop/systemd1/unit/app_2dwitty_2eservice";
/// Long enough that only a hang reaches it.
const HANG: Duration = Duration::from_secs(20);
/// A limit for a placement that is meant to run out of time.
const SHORT: Duration = Duration::from_millis(200);
/// The process to place; it exists only in the test's `/proc`.
const PID: u32 = 4321;

fn terminal(id: u64) -> ScopeLabel {
    ScopeLabel::Terminal(id.into())
}

fn soon() -> Instant {
    Instant::now() + SHORT
}

fn later() -> Instant {
    Instant::now() + HANG
}

/// Puts [`PID`] in the cgroup `path` of the tree at `root`, in one step as the kernel does.
fn move_to(root: &Path, path: &str) {
    let dir = root.join(PID.to_string());
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("next"), format!("0::{path}\n")).unwrap();
    std::fs::rename(dir.join("next"), dir.join("cgroup")).unwrap();
}

/// systemd's reply to `StartTransientUnit`.
fn job() -> Reply {
    let job = Value::Path("/org/freedesktop/systemd1/job/1".into());
    Reply::Ok(Signature::parse("o").unwrap(), vec![job])
}

fn refusal() -> Reply {
    Reply::Error(
        "org.freedesktop.DBus.Error.AccessDenied".into(),
        "no".into(),
    )
}

/// systemd's reply to a unit property's `Get`: a list of one unit.
fn units(name: &str) -> Reply {
    let names = Value::Array(
        Signature::parse("s").unwrap(),
        vec![Value::Str(name.into())],
    );
    let names = Value::Variant(Box::new(names));
    Reply::Ok(Signature::parse("v").unwrap(), vec![names])
}

/// The property `name` in a `StartTransientUnit` call.
fn property_in<'a>(call: &'a Message, name: &str) -> Option<&'a Value> {
    let Some(Value::Array(_, properties)) = call.body.get(2) else {
        panic!("no properties in {call:?}");
    };
    properties.iter().find_map(|property| match property {
        Value::Struct(fields) => match fields.as_slice() {
            [Value::Str(n), Value::Variant(value)] if n == name => Some(&**value),
            _ => None,
        },
        _ => None,
    })
}

/// The scope's name in a `StartTransientUnit` call.
fn name_in(call: &Message) -> String {
    match call.body.first() {
        Some(Value::Str(name)) => name.clone(),
        other => panic!("no unit name: {other:?}"),
    }
}

/// A bus with systemd on it, the process [`PID`] in `/start.scope`, and a clock.
struct Desk {
    bus: Arc<FakeBus>,
    proc: tempfile::TempDir,
    now: Arc<Mutex<Instant>>,
    connections: Arc<Mutex<Vec<Connection>>>,
    _systemd: FakePeer,
}

impl Desk {
    /// `start` answers `StartTransientUnit`, given the call and the root of the test's `/proc`.
    fn new(start: impl FnMut(&Message, &Path) -> Reply + Send + 'static) -> Self {
        Self::bound(start, || units("wayland-session@a.target"))
    }

    /// [`Desk::new`], with `binds_to` answering for the `BindsTo` of this process's unit.
    fn bound(
        mut start: impl FnMut(&Message, &Path) -> Reply + Send + 'static,
        mut binds_to: impl FnMut() -> Reply + Send + 'static,
    ) -> Self {
        let bus = Arc::new(FakeBus::new());
        let proc = tempfile::tempdir().unwrap();
        move_to(proc.path(), "/start.scope");
        let root = proc.path().to_owned();
        let systemd = bus.peer(SYSTEMD);
        systemd.handle(MANAGER_OBJECT, move |call| {
            if call.member.as_deref() == Some("StartTransientUnit") {
                return start(call, &root);
            }
            let unit = Value::Path(UNIT_OBJECT.into());
            Reply::Ok(Signature::parse("o").unwrap(), vec![unit])
        });
        systemd.handle(UNIT_OBJECT, move |get| match get.body.get(1) {
            Some(Value::Str(name)) if name == "PartOf" => units("graphical-session.target"),
            Some(Value::Str(name)) if name == "BindsTo" => binds_to(),
            other => panic!("asked for {other:?}"),
        });
        Self {
            bus,
            proc,
            now: Arc::new(Mutex::new(Instant::now())),
            connections: Arc::default(),
            _systemd: systemd,
        }
    }

    /// A systemd that moves the process before it replies.
    fn moving() -> Self {
        Self::new(|call, root| {
            move_to(root, &format!("/app.slice/{}", name_in(call)));
            job()
        })
    }

    fn scopes(&self) -> SystemdScopes {
        self.scopes_after(|| {})
    }

    /// Scopes that run `before` ahead of each connect.
    fn scopes_after(&self, mut before: impl FnMut() + Send + 'static) -> SystemdScopes {
        let (bus, connections) = (Arc::clone(&self.bus), Arc::clone(&self.connections));
        let now = Arc::clone(&self.now);
        SystemdScopes::new(
            move || {
                before();
                let connection = bus.connect();
                connections.lock().unwrap().push(connection.clone());
                Ok(connection)
            },
            ProcFs::at(self.proc.path()),
            move || *now.lock().unwrap(),
        )
    }

    fn pass(&self, time: Duration) {
        *self.now.lock().unwrap() += time;
    }

    /// The calls of `member` the bus has seen.
    fn calls(&self, member: &str) -> Vec<Message> {
        let log = self.bus.log().into_iter();
        log.filter(|m| m.member.as_deref() == Some(member))
            .collect()
    }

    fn starts(&self) -> usize {
        self.calls("StartTransientUnit").len()
    }
}

#[test]
fn placed_only_once_the_cgroup_says_so() {
    let (sender, asked) = mpsc::channel();
    let desk = Desk::new(move |call, _| {
        sender.send(name_in(call)).unwrap();
        job()
    });
    let scopes = desk.scopes();
    let moved = AtomicBool::new(false);
    std::thread::scope(|s| {
        let placing = s.spawn(|| {
            let placed = scopes.place(PID, terminal(7), later());
            (placed, moved.load(Ordering::SeqCst))
        });
        let name = asked.recv_timeout(HANG).unwrap();
        // Named, but not as the process's own group.
        move_to(desk.proc.path(), &format!("/{name}/inner"));
        // Time for a placement that trusts the reply to return.
        std::thread::sleep(Duration::from_millis(100));
        moved.store(true, Ordering::SeqCst);
        move_to(desk.proc.path(), &format!("/app.slice/{name}"));
        assert_eq!(placing.join().unwrap(), (Ok(()), true));
    });
}

#[test]
fn a_silent_bus_costs_one_wait() {
    let desk = Desk::new(|_, _| Reply::Ignore);
    let scopes = desk.scopes();
    let started = Instant::now();
    let first = scopes.place(PID, terminal(1), started + SHORT);
    let took = started.elapsed();
    assert_eq!(first, Err(ScopeError::TimedOut));
    assert!(took >= SHORT && took < HANG / 2, "{took:?}");

    let asked = desk.starts();
    let started = Instant::now();
    let second = scopes.place(PID, terminal(2), later());
    assert_eq!(second, Err(ScopeError::Paused));
    assert!(started.elapsed() < HANG / 2);
    assert_eq!(desk.starts(), asked);
}

#[test]
fn after_30_s_it_tries_again() {
    let silent = Arc::new(AtomicBool::new(true));
    let is_silent = Arc::clone(&silent);
    let desk = Desk::new(move |call, root| {
        if is_silent.load(Ordering::SeqCst) {
            return Reply::Ignore;
        }
        move_to(root, &format!("/{}", name_in(call)));
        job()
    });
    let scopes = desk.scopes();
    let place = |deadline| scopes.place(PID, terminal(1), deadline);
    assert_eq!(place(soon()), Err(ScopeError::TimedOut));
    silent.store(false, Ordering::SeqCst);
    desk.pass(Duration::from_millis(29_999));
    assert_eq!(place(later()), Err(ScopeError::Paused));
    desk.pass(Duration::from_millis(1));
    assert_eq!(place(later()), Ok(()));
}

#[test]
fn a_bus_that_cannot_be_reached_pauses() {
    let tries = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&tries);
    let connect = move || {
        counted.fetch_add(1, Ordering::SeqCst);
        Err(DbusError::Io(std::io::ErrorKind::ConnectionRefused.into()))
    };
    let scopes = SystemdScopes::new(connect, ProcFs::at("/no/such/proc"), Instant::now);
    let place = || scopes.place(PID, terminal(1), later());
    assert_eq!(place(), Err(ScopeError::NoBus));
    assert_eq!(place(), Err(ScopeError::Paused));
    assert_eq!(tries.load(Ordering::SeqCst), 1);
}

#[test]
fn a_process_that_never_moves_pauses() {
    let desk = Desk::new(|_, _| job());
    let scopes = desk.scopes();
    let first = scopes.place(PID, terminal(1), soon());
    assert_eq!(first, Err(ScopeError::TimedOut));
    let second = scopes.place(PID, terminal(1), later());
    assert_eq!(second, Err(ScopeError::Paused));
}

#[test]
fn a_refusal_does_not_pause() {
    let desk = Desk::new(|_, _| refusal());
    let scopes = desk.scopes();
    let place = || scopes.place(PID, terminal(1), later());
    assert_eq!(place(), Err(ScopeError::Refused));
    let asked = desk.starts();
    assert_eq!(place(), Err(ScopeError::Refused));
    assert!(desk.starts() > asked);
}

#[test]
fn a_process_that_ended_does_not_pause() {
    let desk = Desk::new(|_, root| {
        std::fs::remove_dir_all(root.join(PID.to_string())).unwrap();
        job()
    });
    let scopes = desk.scopes();
    let started = Instant::now();
    let placed = scopes.place(PID, terminal(1), later());
    assert_eq!(placed, Err(ScopeError::Refused));
    assert!(started.elapsed() < HANG / 2);
}

#[test]
fn a_closed_connection_is_opened_again() {
    let desk = Desk::moving();
    let scopes = desk.scopes();
    let place = || scopes.place(PID, terminal(1), later());
    assert_eq!((place(), place()), (Ok(()), Ok(())));
    assert_eq!(desk.connections.lock().unwrap().len(), 1, "kept");
    desk.connections.lock().unwrap()[0].close();
    assert_eq!(place(), Ok(()));
    assert_eq!(desk.connections.lock().unwrap().len(), 2);
}

#[test]
fn another_pid_namespace_is_refused() {
    let desk = Desk::moving();
    desk.bus.set_connection_pid(std::process::id() + 1);
    let scopes = desk.scopes();
    for _ in 0..2 {
        let placed = scopes.place(PID, terminal(1), later());
        assert_eq!(placed, Err(ScopeError::ForeignPids));
    }
    assert_eq!(desk.starts(), 0);
    assert_eq!(desk.calls("GetConnectionUnixProcessID").len(), 1);
}

#[test]
fn a_scope_is_part_of_all_that_this_process_stops_with() {
    let desk = Desk::moving();
    let scopes = desk.scopes();
    for id in 1..3 {
        assert_eq!(scopes.place(PID, terminal(id), later()), Ok(()));
    }
    let asked = desk.calls("GetUnitByPID");
    assert_eq!(asked.len(), 1, "once per connection");
    assert_eq!(asked[0].body, [Value::U32(std::process::id())]);
    let starts = desk.calls("StartTransientUnit");
    assert_eq!(starts.len(), 2);
    let list = |sig, items| Value::Array(Signature::parse(sig).unwrap(), items);
    let both = ["graphical-session.target", "wayland-session@a.target"];
    let both = list("s", both.map(|u| Value::Str(u.into())).to_vec());
    for start in &starts {
        assert_eq!(property_in(start, "PartOf"), Some(&both));
        // A scope's own `BindsTo` would start the other unit.
        assert_eq!(property_in(start, "BindsTo"), None);
        let pids = list("u", vec![Value::U32(PID)]);
        assert_eq!(property_in(start, "PIDs"), Some(&pids));
    }
}

/// A scope that lacks one of them could outlive the session.
#[test]
fn nothing_is_placed_while_what_this_process_stops_with_is_unknown() {
    let desk = Desk::bound(|_, _| job(), refusal);
    let scopes = desk.scopes();
    let placed = scopes.place(PID, terminal(1), later());
    assert_eq!(placed, Err(ScopeError::Refused));
    assert_eq!(desk.starts(), 0);
}

#[test]
fn a_late_connection_is_used_later() {
    let desk = Desk::moving();
    let (open, gate) = mpsc::channel::<()>();
    let scopes = desk.scopes_after(move || gate.recv_timeout(HANG).unwrap());
    let place = |deadline| scopes.place(PID, terminal(1), deadline);
    let started = Instant::now();
    assert_eq!(place(soon()), Err(ScopeError::TimedOut));
    assert_eq!(place(later()), Err(ScopeError::Paused));
    // Both while the thread is still connecting.
    assert!(started.elapsed() < HANG / 2);

    open.send(()).unwrap();
    desk.pass(PAUSE);
    assert_eq!(place(later()), Ok(()));
    assert_eq!(desk.connections.lock().unwrap().len(), 1);
    assert_eq!(desk.starts(), 1, "the late request was skipped");
}

#[test]
fn a_thread_that_panicked_is_an_error_at_once() {
    let desk = Desk::moving();
    let scopes = desk.scopes_after(|| panic!("a connect that panics, on purpose"));
    let started = Instant::now();
    for _ in 0..2 {
        // First the request the thread panics on, then one it is no longer there for.
        let placed = scopes.place(PID, terminal(1), later());
        assert_eq!(placed, Err(ScopeError::NoBus));
        desk.pass(PAUSE);
    }
    assert!(started.elapsed() < HANG / 2);
}

#[test]
fn dropping_the_scopes_ends_their_thread() {
    let desk = Desk::moving();
    let (held_by_thread, ended) = mpsc::channel::<()>();
    let scopes = desk.scopes_after(move || {
        let _ = &held_by_thread;
    });
    assert_eq!(scopes.place(PID, terminal(1), later()), Ok(()));
    let closed = desk.connections.lock().unwrap().remove(0).closed();
    assert_eq!(ended.try_recv(), Err(mpsc::TryRecvError::Empty));
    drop(scopes);
    assert_eq!(
        ended.recv_timeout(HANG),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert_eq!(
        closed.recv_timeout(HANG),
        Err(crossbeam_channel::RecvTimeoutError::Disconnected)
    );
}

#[test]
fn placements_that_fail_together_begin_one_pause() {
    let start = Instant::now();
    let mut pause = Pause::default();
    assert!(!pause.is_on(start));
    assert!(pause.begin(start));
    let next = start + Duration::from_secs(20);
    assert!(!pause.begin(next), "already on");
    assert!(pause.is_on(next));
    assert!(!pause.is_on(start + PAUSE), "not made longer");
    assert!(pause.begin(start + PAUSE));
}

#[test]
fn scopes_are_used_only_below_the_user_manager() {
    let used = |cgroup| below_user_manager(cgroup, 1000);
    assert!(used(
        "/user.slice/user-1000.slice/user@1000.service/app.slice/x.service"
    ));
    for other in [
        "/user.slice/user-1000.slice/session-2.scope",
        "/",
        "/user.slice/user-1001.slice/user@1001.service/app.slice/x.service",
        "/user.slice/user-1000.slice/user@1000.service",
        "/user.slice/not-user@1000.service/x.service",
    ] {
        assert!(!used(other), "{other}");
    }

    let cgroup = Some("/user.slice/user-1000.slice/user@1000.service/app.slice/x.service");
    let runtime = Some(Path::new("/run/user/1000"));
    assert_eq!(
        user_bus(cgroup, 1000, runtime),
        Some("/run/user/1000/bus".into())
    );
    assert_eq!(user_bus(None, 1000, runtime), None, "no `0::` line");
    assert_eq!(user_bus(Some("/"), 1000, runtime), None);
    assert_eq!(user_bus(cgroup, 1000, None), None);
    assert_eq!(user_bus(cgroup, 1000, Some(Path::new("run"))), None);
}

#[test]
fn two_scopes_of_one_terminal_have_different_names() {
    let desk = Desk::moving();
    let scopes = desk.scopes();
    let labels = [
        terminal(7),
        terminal(7),
        ScopeLabel::Server,
        ScopeLabel::Window,
    ];
    for label in labels {
        assert_eq!(scopes.place(PID, label, later()), Ok(()));
    }
    let starts = desk.calls("StartTransientUnit");
    let names: Vec<String> = starts.iter().map(name_in).collect();
    assert_eq!(names.len(), 4);
    assert_ne!(names[0], names[1]);
    let prefixes = [
        "witty-terminal-7-",
        "witty-terminal-7-",
        "witty-server-",
        "witty-window-",
    ];
    for (name, prefix) in names.iter().zip(prefixes) {
        let nonce = name
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_suffix(".scope"));
        assert!(nonce.is_some_and(|n| !n.is_empty()), "{name}");
    }
}
