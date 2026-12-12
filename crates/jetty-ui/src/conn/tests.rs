//! The connection's tests: the scripted [`Fake`] transport, the handshake,
//! the threads, the server's process, and connecting over a real socket.

use super::connect::connect_or_start_at;
use super::server_process::{SERVER_NAME, ServerProcess, stop_process};
use super::transport::SharedStream;
use super::*;
use jetty_protocol::{FrameReader, MAX_HANDSHAKE_FRAME, PROTO_VERSION, write_msg};
use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::time::Instant;

type Script = VecDeque<io::Result<Option<ServerMsg>>>;

/// A transport that plays back a script and records what is sent.
struct Fake {
    script: Mutex<Script>,
    sent: Arc<Mutex<Vec<ClientMsg>>>,
    send_delay: Duration,
    /// How many sends succeed; every later one fails with `BrokenPipe`.
    sends_ok: AtomicUsize,
    /// How many sends failed.
    failed_sends: AtomicUsize,
    /// Wait this long before each receive.
    recv_delay: Duration,
    /// How many times `close` was called.
    closes: AtomicUsize,
    /// Each receive waits until the test opens this.
    recv_gate: Option<Gate>,
}

/// A gate receives wait on until the test opens it.
#[derive(Default)]
struct Gate {
    open: Mutex<bool>,
    opened: std::sync::Condvar,
}

impl Gate {
    fn wait(&self) {
        let mut open = lock(&self.open);
        while !*open {
            open = self.opened.wait(open).expect("the gate's lock");
        }
    }

    fn open(&self) {
        *lock(&self.open) = true;
        self.opened.notify_all();
    }
}

impl Fake {
    fn new(script: Vec<io::Result<Option<ServerMsg>>>) -> (Self, Arc<Mutex<Vec<ClientMsg>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let fake = Self {
            script: Mutex::new(script.into()),
            sent: Arc::clone(&sent),
            send_delay: Duration::ZERO,
            sends_ok: AtomicUsize::new(usize::MAX),
            failed_sends: AtomicUsize::new(0),
            recv_delay: Duration::ZERO,
            closes: AtomicUsize::new(0),
            recv_gate: None,
        };
        (fake, sent)
    }
}

impl Transport for Fake {
    fn send(&self, m: &ClientMsg) -> io::Result<()> {
        thread::sleep(self.send_delay);
        if self
            .sends_ok
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_err()
        {
            self.failed_sends.fetch_add(1, Ordering::SeqCst);
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        lock(&self.sent).push(m.clone());
        Ok(())
    }

    fn recv_timeout(&self, d: Duration) -> io::Result<Option<ServerMsg>> {
        thread::sleep(self.recv_delay);
        if let Some(gate) = &self.recv_gate {
            gate.wait();
        }
        let next = lock(&self.script).pop_front();
        next.unwrap_or_else(|| {
            thread::sleep(d.min(Duration::from_millis(5)));
            Ok(None)
        })
    }

    fn close(&self) {
        self.closes.fetch_add(1, Ordering::SeqCst);
    }
}

/// A fake the test keeps a handle on, to see when the threads let go.
struct Shared2(Arc<Fake>);

impl Transport for Shared2 {
    fn send(&self, m: &ClientMsg) -> io::Result<()> {
        self.0.send(m)
    }
    fn recv_timeout(&self, d: Duration) -> io::Result<Option<ServerMsg>> {
        self.0.recv_timeout(d)
    }
    fn close(&self) {
        self.0.close();
    }
}

fn welcome() -> ServerMsg {
    ServerMsg::Welcome {
        proto: PROTO_VERSION,
        server_version: "0.1.0".into(),
    }
}

fn eof() -> io::Result<Option<ServerMsg>> {
    Err(io::ErrorKind::UnexpectedEof.into())
}

fn notice(text: &str) -> ServerMsg {
    ServerMsg::notice(text)
}

fn no_repaint() -> Box<dyn Fn() + Send> {
    Box::new(|| {})
}

fn no_trace() -> Arc<FrameStamps> {
    Arc::new(FrameStamps::new(false))
}

fn wait_for(c: &Connection, what: &str, ok: impl Fn(&ConnState) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !ok(&c.state()) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {what}; state {:?}",
            c.state()
        );
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn hello_goes_first_and_welcome_makes_the_connection_ready() {
    let (fake, sent) = Fake::new(vec![Ok(Some(welcome()))]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    let deadline = Instant::now() + Duration::from_secs(3);
    while lock(&sent).len() < 3 {
        assert!(Instant::now() < deadline, "messages were not sent");
        thread::sleep(Duration::from_millis(2));
    }
    let sent = lock(&sent);
    assert!(matches!(sent[0], ClientMsg::Hello { proto, .. } if proto == PROTO_VERSION));
    assert!(matches!(sent[1], ClientMsg::Attach { .. }));
    assert!(matches!(sent[2], ClientMsg::Pace { .. }));
}

/// A window queues messages before `Welcome` arrives: none is written before it, and then they follow `Attach`,
/// in order.
#[test]
fn messages_queued_before_welcome_follow_attach_in_order() {
    let (mut fake, _) = Fake::new(vec![Ok(Some(welcome()))]);
    fake.recv_gate = Some(Gate::default());
    let fake = Arc::new(fake);
    let c = Connection::new(
        Shared2(Arc::clone(&fake)),
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    let (first, second) = (
        ClientMsg::Pace { refresh_hz: 30.0 },
        ClientMsg::Pace { refresh_hz: 60.0 },
    );
    c.send(first.clone());
    c.send(second.clone());
    let deadline = Instant::now() + Duration::from_secs(3);
    while lock(&fake.sent).len() < 2 {
        assert!(Instant::now() < deadline, "Hello and Attach were not sent");
        thread::sleep(Duration::from_millis(2));
    }
    // Time for a writer that did not wait to write what was queued.
    thread::sleep(Duration::from_millis(30));
    {
        let sent = lock(&fake.sent);
        assert!(
            matches!(
                sent.as_slice(),
                [ClientMsg::Hello { .. }, ClientMsg::Attach { .. }]
            ),
            "nothing is written before Welcome: {sent:?}"
        );
    }
    assert_eq!(c.state(), ConnState::Connecting);
    fake.recv_gate.as_ref().expect("the gate is set").open();
    wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    while lock(&fake.sent).len() < 4 {
        assert!(
            Instant::now() < deadline,
            "the queued messages were not sent"
        );
        thread::sleep(Duration::from_millis(2));
    }
    let sent = lock(&fake.sent);
    assert!(
        matches!(
            sent.as_slice(),
            [ClientMsg::Hello { .. }, ClientMsg::Attach { .. }, a, b]
                if *a == first && *b == second
        ),
        "{sent:?}"
    );
}

fn test_hello() -> ClientHello {
    ClientHello {
        client_version: "0.1.0".into(),
        attach: AttachTo::Default,
        launch: None,
        env: ClientEnv::default(),
    }
}

#[test]
fn welcome_at_a_supported_older_version_is_accepted() {
    let shared = Shared::new();
    let older = PROTO_VERSION - 3;
    let msg = ServerMsg::Welcome {
        proto: older,
        server_version: "0.9.0".into(),
    };
    let (fake, _) = Fake::new(vec![Ok(Some(msg))]);
    assert!(handshake(
        &fake,
        &shared,
        test_hello(),
        &[PROTO_VERSION, older]
    ));
    assert_eq!(*lock(&shared.state), ConnState::Ready);
    assert_eq!(shared.proto(), Some(older));
}

#[test]
fn welcome_at_an_unsupported_version_is_incompatible() {
    let shared = Shared::new();
    let msg = ServerMsg::Welcome {
        proto: PROTO_VERSION - 1,
        server_version: "0.9.0".into(),
    };
    let (fake, _) = Fake::new(vec![Ok(Some(msg))]);
    assert!(!handshake(&fake, &shared, test_hello(), &[PROTO_VERSION]));
    assert!(matches!(
        *lock(&shared.state),
        ConnState::Incompatible { .. }
    ));
    assert_eq!(shared.proto(), None);
}

/// The server refused and closed before `Attach` was written: the window
/// shows the refusal, not a hang-up.
#[test]
fn a_refusal_behind_a_failed_write_is_incompatible() {
    let msg = ServerMsg::Incompatible {
        server_proto: PROTO_VERSION + 1,
        server_version: "9.9.9".into(),
    };
    let (fake, _) = Fake::new(vec![Ok(Some(msg)), eof()]);
    fake.sends_ok.store(1, Ordering::SeqCst);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "Incompatible", |s| {
        matches!(s, ConnState::Incompatible { .. })
    });
    assert_eq!(
        c.state(),
        ConnState::Incompatible {
            server_version: "9.9.9".into(),
            server_proto: PROTO_VERSION + 1,
        }
    );
}

/// A message before `Welcome`, and a second handshake answer after it,
/// end the connection as the server gone.
#[test]
fn a_handshake_out_of_order_is_server_gone() {
    let (fake, _) = Fake::new(vec![Ok(Some(notice("early"))), Ok(Some(welcome()))]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
    assert_eq!(c.try_iter().count(), 0, "nothing reaches the UI");

    let (fake, _) = Fake::new(vec![Ok(Some(welcome())), Ok(Some(welcome()))]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
}

#[test]
fn proto_is_none_before_welcome() {
    let (fake, _sent) = Fake::new(vec![]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    assert_eq!(c.proto(), None);
}

#[test]
fn attach_follows_hello() {
    let to = AttachTo::Workspace(5.into());
    let (fake, sent) = Fake::new(vec![Ok(Some(welcome()))]);
    let c = Connection::new(fake, to.clone(), None, ClientEnv::default(), no_repaint()).unwrap();
    wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    let deadline = Instant::now() + Duration::from_secs(3);
    while lock(&sent).len() < 2 {
        assert!(Instant::now() < deadline, "messages were not sent");
        thread::sleep(Duration::from_millis(2));
    }
    let sent = lock(&sent);
    assert!(matches!(sent[0], ClientMsg::Hello { .. }));
    assert_eq!(
        sent[1],
        ClientMsg::Attach {
            to,
            launch: None,
            env: Box::default()
        }
    );
}

#[test]
fn attach_carries_the_launch() {
    let to = AttachTo::NewWorkspace {
        cwd_from: Some(3.into()),
        name: None,
    };
    let mut launch = LaunchSpec::default();
    launch.profile = jetty_protocol::WireName::cut("Claude Code here");
    launch.command = [jetty_protocol::WireText::cut("claude")].into();
    launch.agent = Some(jetty_protocol::WireText::cut("claude-code"));
    let (fake, sent) = Fake::new(vec![Ok(Some(welcome()))]);
    let c = Connection::new(
        fake,
        to.clone(),
        Some(launch.clone()),
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    let deadline = Instant::now() + Duration::from_secs(3);
    while lock(&sent).len() < 2 {
        assert!(Instant::now() < deadline, "messages were not sent");
        thread::sleep(Duration::from_millis(2));
    }
    let sent = lock(&sent);
    assert_eq!(
        sent[1],
        ClientMsg::Attach {
            to,
            launch: Some(launch),
            env: Box::default()
        }
    );
}

#[test]
fn attach_carries_the_clients_session_variables() {
    let mut env = ClientEnv::default();
    env.display = Some(jetty_protocol::WireText::cut(":0"));
    env.wayland_display = Some(jetty_protocol::WireText::cut("wayland-1"));
    env.ssh_auth_sock = Some(jetty_protocol::WireText::cut(
        "/run/user/1000/ssh-agent.socket",
    ));
    env.session_bus = Some(jetty_protocol::WireText::cut(
        "unix:path=/run/user/1000/bus",
    ));
    let (fake, sent) = Fake::new(vec![Ok(Some(welcome()))]);
    let c = Connection::new(fake, AttachTo::Default, None, env.clone(), no_repaint()).unwrap();
    wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    let deadline = Instant::now() + Duration::from_secs(3);
    while lock(&sent).len() < 2 {
        assert!(Instant::now() < deadline, "messages were not sent");
        thread::sleep(Duration::from_millis(2));
    }
    let sent = lock(&sent);
    assert_eq!(
        sent[1],
        ClientMsg::Attach {
            to: AttachTo::Default,
            launch: None,
            env: Box::new(env)
        }
    );
}

/// The latency trace: the reader stamps an update's `seq` before the UI
/// sees it.
#[test]
fn the_reader_stamps_each_update_on_arrival() {
    let mut update = jetty_protocol::TermUpdate::default();
    (update.seq, update.cols, update.rows) = (3, 10, 1);
    update.row_starts = vec![jetty_protocol::Pos::default()];
    let (fake, _) = Fake::new(vec![
        Ok(Some(welcome())),
        Ok(Some(ServerMsg::TermUpdate(update))),
    ]);
    let trace = Arc::new(FrameStamps::new(true));
    let before = jetty_platform::monotonic_ns();
    let c = Connection::traced(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
        Arc::clone(&trace),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while c.try_iter().next().is_none() {
        assert!(Instant::now() < deadline, "the update never arrived");
        thread::sleep(Duration::from_millis(2));
    }
    let received = trace.drawn(3).expect("the update was stamped");
    assert!((before..=jetty_platform::monotonic_ns()).contains(&received));
}

#[test]
fn client_reports_server_gone() {
    let (fake, _) = Fake::new(vec![Ok(Some(welcome())), eof()]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
}

#[test]
fn incompatible_server_state() {
    let msg = ServerMsg::Incompatible {
        server_proto: PROTO_VERSION + 1,
        server_version: "9.9.9".into(),
    };
    // The server hangs up after refusing; that must not read as "gone".
    let (fake, _) = Fake::new(vec![Ok(Some(msg)), eof()]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "Incompatible", |s| {
        matches!(s, ConnState::Incompatible { .. })
    });
    thread::sleep(Duration::from_millis(30));
    assert_eq!(
        c.state(),
        ConnState::Incompatible {
            server_version: "9.9.9".into(),
            server_proto: PROTO_VERSION + 1,
        }
    );
}

#[test]
fn incompatible_reports_the_server_proto() {
    let msg = ServerMsg::Incompatible {
        server_proto: 2,
        server_version: "0.0.9".into(),
    };
    let (fake, _) = Fake::new(vec![Ok(Some(msg)), eof()]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "Incompatible", |s| {
        matches!(s, ConnState::Incompatible { .. })
    });
    assert!(matches!(
        c.state(),
        ConnState::Incompatible {
            server_proto: 2,
            ..
        }
    ));
}

#[test]
fn stop_server_is_unsupported_on_other_transports() {
    let (fake, _) = Fake::new(vec![]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    assert!(matches!(
        c.stop_server(Duration::from_millis(10)),
        Err(StopError::Unsupported)
    ));
}

/// A child process killed and reaped on drop, so a failing test leaves
/// nothing running.
struct ChildGuard(std::process::Child);

impl ChildGuard {
    fn id(&self) -> u32 {
        self.0.id()
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Waits until process `pid` is named `name` (after its `exec`).
fn wait_named(pid: u32, name: &str) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while jetty_platform::process_name(pid).as_deref() != Some(name) {
        assert!(Instant::now() < deadline, "{name} never started");
        thread::sleep(Duration::from_millis(2));
    }
}

/// Starts `sh -c script` and waits for its first output line, so the
/// script's traps are set before the test signals it.
fn ready_child(script: &str) -> (ChildGuard, ServerProcess) {
    use std::io::BufRead;
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg(script)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn sh");
    let out = child.stdout.take().expect("stdout");
    let child = ChildGuard(child);
    let mut line = String::new();
    std::io::BufReader::new(out)
        .read_line(&mut line)
        .expect("ready line");
    assert_eq!(line.trim(), "ready");
    let proc = ServerProcess::open(child.id()).expect("pidfd");
    (child, proc)
}

#[test]
fn stop_refuses_a_process_that_is_not_the_server() {
    let (child, proc) = ready_child("echo ready; exec sleep 30");
    // Wait for the exec so the name is `sleep`, not `sh`.
    wait_named(child.id(), "sleep");
    assert!(matches!(
        stop_process(&proc, SERVER_NAME, Duration::from_millis(10)),
        Err(StopError::NotOurServer)
    ));
    assert!(!proc.pidfd.has_exited(), "a refused stop sends no signal");
}

#[test]
fn stop_sends_term_then_kill() {
    // Exits on SIGTERM.
    let (child, proc) = ready_child("echo ready; exec sleep 30");
    wait_named(child.id(), "sleep");
    let t0 = Instant::now();
    stop_process(&proc, "sleep", Duration::from_secs(5)).expect("stopped by TERM");
    assert!(
        t0.elapsed() < Duration::from_secs(5),
        "TERM alone stopped it"
    );
    drop(child);

    // Ignores SIGTERM: SIGKILL after the grace period.
    let (child, proc) = ready_child("trap '' TERM; echo ready; while :; do sleep 0.05; done");
    let name = jetty_platform::process_name(child.id()).expect("name");
    let t0 = Instant::now();
    stop_process(&proc, &name, Duration::from_millis(200)).expect("stopped by KILL");
    assert!(
        t0.elapsed() >= Duration::from_millis(200),
        "waited the grace period"
    );
    assert!(proc.pidfd.has_exited());
}

#[test]
fn welcome_with_another_protocol_version_is_incompatible() {
    let msg = ServerMsg::Welcome {
        proto: PROTO_VERSION + 1,
        server_version: "9.9.9".into(),
    };
    let (fake, _) = Fake::new(vec![Ok(Some(msg))]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "Incompatible", |s| {
        matches!(s, ConnState::Incompatible { .. })
    });
}

#[test]
fn window_closed_is_not_server_gone() {
    let (fake, _) = Fake::new(vec![
        Ok(Some(welcome())),
        Ok(Some(notice("bye"))),
        Ok(Some(ServerMsg::WindowClosed)),
        eof(),
    ]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "Closed", |s| *s == ConnState::Closed);
    thread::sleep(Duration::from_millis(30));
    assert_eq!(c.state(), ConnState::Closed);
    // Messages before WindowClosed were delivered.
    assert_eq!(c.try_iter().collect::<Vec<_>>(), vec![notice("bye")]);
}

#[test]
fn write_error_does_not_preempt_window_closed() {
    // The server wrote WindowClosed and hung up; our send (after the
    // handshake's two) hits a broken pipe before the reader gets to the
    // buffered message.
    let (mut fake, _) = Fake::new(vec![Ok(Some(welcome())), Ok(Some(ServerMsg::WindowClosed))]);
    fake.sends_ok = AtomicUsize::new(2);
    fake.recv_delay = Duration::from_millis(100);
    let fake = Arc::new(fake);
    let c = Connection::new(
        Shared2(Arc::clone(&fake)),
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    let deadline = Instant::now() + Duration::from_secs(3);
    while fake.failed_sends.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "the writer's send did not fail");
        thread::sleep(Duration::from_millis(2));
    }
    assert_ne!(c.state(), ConnState::ServerGone, "writer must not classify");
    wait_for(&c, "Closed", |s| *s == ConnState::Closed);
}

#[test]
fn write_error_then_eof_is_server_gone() {
    let (mut fake, _) = Fake::new(vec![Ok(Some(welcome())), eof()]);
    fake.sends_ok = AtomicUsize::new(0);
    fake.recv_delay = Duration::from_millis(50);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
}

#[test]
fn invalid_server_message_is_server_gone() {
    let mut bad = jetty_protocol::TermUpdate::default();
    bad.cols = 0;
    bad.rows = 24;
    let (fake, _) = Fake::new(vec![
        Ok(Some(welcome())),
        Ok(Some(ServerMsg::TermUpdate(bad))),
        Ok(Some(notice("after"))),
    ]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
    // Nothing from or after the invalid message reaches the UI.
    assert_eq!(c.try_iter().count(), 0);
}

#[test]
fn a_bad_message_closes_the_transport_and_ends_sends() {
    let mut bad = jetty_protocol::TermUpdate::default();
    bad.cols = 0;
    bad.rows = 24;
    let unsupported = ServerMsg::Welcome {
        proto: u32::MAX,
        server_version: "9".into(),
    };
    let decode_error = || Err(io::Error::new(io::ErrorKind::InvalidData, "undecodable"));
    let cases: Vec<(&str, io::Result<Option<ServerMsg>>)> = vec![
        ("invalid message", Ok(Some(ServerMsg::TermUpdate(bad)))),
        ("unsupported welcome", Ok(Some(unsupported))),
        ("decode error", decode_error()),
    ];
    for (what, ending) in cases {
        let (fake, _) = Fake::new(vec![ending]);
        let fake = Arc::new(fake);
        let c = Connection::new(
            Shared2(Arc::clone(&fake)),
            AttachTo::Default,
            None,
            ClientEnv::default(),
            no_repaint(),
        )
        .unwrap();
        // Queued while connecting, or dropped once the reader ended: never
        // written either way.
        c.send(ClientMsg::Pace { refresh_hz: 30.0 });
        wait_for(&c, what, |s| {
            !matches!(s, ConnState::Connecting | ConnState::Ready)
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        // The reader closes after it set the state: wait for the close.
        while fake.closes.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "{what}: transport not closed");
            thread::sleep(Duration::from_millis(2));
        }
        // The reader and the writer each hold an `Arc` of the transport;
        // only the connection's own is left once both returned.
        let holders = || {
            (&*c.transport as &dyn std::any::Any)
                .downcast_ref::<Arc<Shared2>>()
                .map_or(0, Arc::strong_count)
        };
        while holders() > 1 {
            assert!(Instant::now() < deadline, "{what}: threads still run");
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(fake.closes.load(Ordering::SeqCst), 1, "{what}");
        c.send(ClientMsg::Pace { refresh_hz: 60.0 });
        // The handshake wrote `Hello` and `Attach` before it read the
        // answer; nothing queued, before or after the end, is written.
        let sent = lock(&fake.sent);
        assert!(
            matches!(
                sent.as_slice(),
                [ClientMsg::Hello { .. }, ClientMsg::Attach { .. }]
            ),
            "{what}: nothing after the end is written; sent {sent:?}"
        );
    }
}

#[test]
fn a_pair_that_ended_takes_no_message_and_no_welcome() {
    // As the reader does: it stops at the end, so nothing after it
    // reaches the window, and a known end is never undone.
    let notice = |t: &str| ServerMsg::Notice {
        text: jetty_protocol::WireText::try_new(t).unwrap(),
    };
    let (c, peer) = Connection::pair();
    peer.ready(PROTO_VERSION);
    peer.deliver(notice("before"));
    peer.end(ConnState::ServerGone);
    peer.deliver(notice("after"));
    peer.ready(PROTO_VERSION);
    assert_eq!(c.state(), ConnState::ServerGone);
    let got: Vec<_> = c.try_iter().collect();
    assert_eq!(got, [notice("before")]);
    // `WindowClosed` ends it in-band: what follows is dropped too.
    let (c, peer) = Connection::pair();
    peer.ready(PROTO_VERSION);
    peer.deliver(ServerMsg::WindowClosed);
    peer.deliver(notice("after"));
    assert_eq!(c.state(), ConnState::Closed);
    assert_eq!(c.try_iter().count(), 0);
}

#[test]
fn a_send_while_ready_is_written() {
    let (fake, sent) = Fake::new(vec![Ok(Some(welcome()))]);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    let deadline = Instant::now() + Duration::from_secs(3);
    while !lock(&sent).contains(&ClientMsg::Pace { refresh_hz: 60.0 }) {
        assert!(
            Instant::now() < deadline,
            "the send never reached the transport"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn messages_arrive_in_order_and_each_requests_a_repaint() {
    let (fake, _) = Fake::new(vec![
        Ok(Some(welcome())),
        Ok(Some(notice("one"))),
        Ok(Some(notice("two"))),
    ]);
    let count = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&count);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        Box::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .unwrap();
    let mut got = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(3);
    while got.len() < 2 {
        assert!(Instant::now() < deadline, "messages did not arrive");
        got.extend(c.try_iter());
        thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(got, vec![notice("one"), notice("two")]);
    assert!(
        count.load(Ordering::SeqCst) >= 3,
        "welcome and two messages"
    );
}

#[test]
fn send_does_not_block_on_a_slow_transport() {
    let (mut fake, sent) = Fake::new(vec![Ok(Some(welcome()))]);
    fake.send_delay = Duration::from_millis(100);
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    let t0 = Instant::now();
    for _ in 0..20 {
        c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    }
    assert!(t0.elapsed() < Duration::from_millis(50), "send blocked");
    drop(c);
    drop(sent);
}

#[test]
fn dropping_the_connection_stops_the_threads() {
    let (fake, _) = Fake::new(vec![]);
    let fake = Arc::new(fake);
    let c = Connection::new(
        Shared2(Arc::clone(&fake)),
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
    )
    .unwrap();
    drop(c);
    let deadline = Instant::now() + Duration::from_secs(3);
    while Arc::strong_count(&fake) > 1 {
        assert!(
            Instant::now() < deadline,
            "threads still hold the transport"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

/// A one-shot server: accepts one client, answers `Hello` with `Welcome`.
fn serve_once(path: &Path) -> thread::JoinHandle<()> {
    let listener = jetty_platform::listen_at(path).expect("listen");
    thread::spawn(move || {
        let stream = jetty_platform::accept(&listener).expect("accept");
        let mut reader = FrameReader::new(SharedStream(Arc::new(stream)));
        let hello = reader
            .read_msg::<ClientMsg>()
            .expect("read")
            .expect("hello");
        assert!(matches!(hello, ClientMsg::Hello { .. }));
        let stream = Arc::clone(&reader.get_ref().0);
        write_msg(&mut &*stream, &welcome()).expect("welcome");
        write_msg(&mut &*stream, &ServerMsg::WindowClosed).expect("closed");
    })
}

#[test]
fn connects_to_a_running_server_without_starting_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let server = serve_once(&path);
    let c = connect_or_start_at(
        &path,
        || panic!("must not start a server"),
        Duration::from_secs(1),
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
        no_trace(),
    )
    .unwrap();
    wait_for(&c, "Closed", |s| *s == ConnState::Closed);
    server.join().unwrap();
}

/// The handshake's answer is read under the handshake's frame cap; once welcomed, the server's cap applies.
#[test]
fn a_frame_over_the_handshake_cap_arrives_once_welcomed() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = jetty_platform::listen_at(&path).expect("listen");
    let text = "a".repeat(MAX_HANDSHAKE_FRAME + 1024);
    let sent = text.clone();
    let server = thread::spawn(move || {
        let stream = jetty_platform::accept(&listener).expect("accept");
        let mut reader = FrameReader::new(SharedStream(Arc::new(stream)));
        let hello = reader.read_msg::<ClientMsg>().expect("read");
        assert!(matches!(hello, Some(ClientMsg::Hello { .. })));
        let stream = Arc::clone(&reader.get_ref().0);
        write_msg(&mut &*stream, &welcome()).expect("welcome");
        let big = ServerMsg::SelectedText {
            text: jetty_protocol::WireText::cut(sent),
        };
        write_msg(&mut &*stream, &big).expect("big frame");
        // Keep the connection open: the client must not have hung up on the frame.
        thread::sleep(Duration::from_millis(300));
        stream
    });
    let c = connect_or_start_at(
        &path,
        || panic!("must not start a server"),
        Duration::from_secs(1),
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
        no_trace(),
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut got = None;
    while got.is_none() {
        assert!(Instant::now() < deadline, "the big frame never arrived");
        got = c
            .try_iter()
            .find(|m| matches!(m, ServerMsg::SelectedText { .. }));
        thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(got, Some(ServerMsg::SelectedText { text: t }) if t.as_str() == text));
    assert_eq!(c.state(), ConnState::Ready);
    let _stream = server.join().unwrap();
}

#[test]
fn starts_the_server_once_and_retries_until_it_listens() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let started = Arc::new(AtomicUsize::new(0));
    let (flag, p) = (Arc::clone(&started), path.clone());
    let server = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&server);
    let c = connect_or_start_at(
        &path,
        move || {
            flag.fetch_add(1, Ordering::SeqCst);
            // The "server" takes a moment to come up.
            *lock(&slot) = Some(thread::spawn(move || {
                thread::sleep(Duration::from_millis(150));
                serve_once(&p).join().unwrap();
            }));
            Ok(())
        },
        Duration::from_secs(3),
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
        no_trace(),
    )
    .unwrap();
    wait_for(&c, "Ready or Closed", |s| {
        matches!(s, ConnState::Ready | ConnState::Closed)
    });
    assert_eq!(started.load(Ordering::SeqCst), 1);
    let handle = lock(&server).take().unwrap();
    handle.join().unwrap();
}

/// A one-shot server that reports the `Attach` its client sent.
fn serve_once_reporting_attach(path: &Path) -> thread::JoinHandle<AttachTo> {
    let listener = jetty_platform::listen_at(path).expect("listen");
    thread::spawn(move || {
        let stream = jetty_platform::accept(&listener).expect("accept");
        let mut reader = FrameReader::new(SharedStream(Arc::new(stream)));
        let mut read = || reader.read_msg::<ClientMsg>().expect("read").expect("msg");
        assert!(matches!(read(), ClientMsg::Hello { .. }));
        let ClientMsg::Attach { to, .. } = read() else {
            panic!("no Attach");
        };
        let stream = Arc::clone(&reader.get_ref().0);
        write_msg(&mut &*stream, &welcome()).expect("welcome");
        write_msg(&mut &*stream, &ServerMsg::WindowClosed).expect("closed");
        to
    })
}

#[test]
fn an_overview_attach_that_starts_the_server_stays_an_overview() {
    // A running server: the window has no workspace.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let server = serve_once_reporting_attach(&path);
    let c = connect_or_start_at(
        &path,
        || panic!("must not start a server"),
        Duration::from_secs(1),
        AttachTo::Overview,
        None,
        ClientEnv::default(),
        no_repaint(),
        no_trace(),
    )
    .unwrap();
    assert_eq!(server.join().unwrap(), AttachTo::Overview);
    assert_eq!(c.attach(), &AttachTo::Overview);
    drop(c);

    // No server: it is started, and the window still attaches with no
    // workspace (the empty window keeps the server, ADR-0035): no stray
    // shell.
    let path = dir.path().join("t.sock");
    let server = Arc::new(Mutex::new(None));
    let (slot, p) = (Arc::clone(&server), path.clone());
    let c = connect_or_start_at(
        &path,
        move || {
            *lock(&slot) = Some(serve_once_reporting_attach(&p));
            Ok(())
        },
        Duration::from_secs(3),
        AttachTo::Overview,
        None,
        ClientEnv::default(),
        no_repaint(),
        no_trace(),
    )
    .unwrap();
    let handle = lock(&server).take().unwrap();
    assert_eq!(handle.join().unwrap(), AttachTo::Overview);
    assert_eq!(c.attach(), &AttachTo::Overview, "what the app reads");
    drop(c);
}

#[test]
fn gives_up_when_the_server_never_appears() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("none.sock");
    let t0 = Instant::now();
    let r = connect_or_start_at(
        &path,
        || Ok(()),
        Duration::from_millis(300),
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
        no_trace(),
    );
    assert!(matches!(r, Err(UiError::Connect(_))));
    assert!(t0.elapsed() >= Duration::from_millis(300));
    assert!(t0.elapsed() < Duration::from_secs(2));
}

#[test]
fn a_failing_start_is_reported() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("none.sock");
    let r = connect_or_start_at(
        &path,
        || Err(io::Error::other("no binary")),
        Duration::from_millis(300),
        AttachTo::Default,
        None,
        ClientEnv::default(),
        no_repaint(),
        no_trace(),
    );
    assert!(matches!(r, Err(UiError::StartServer(_))));
}
