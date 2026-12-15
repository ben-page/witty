//! The connection's tests: the scripted [`Fake`] transport, the handshake,
//! the threads, the server's process, and connecting over a real socket.
//!
//! No test sleeps: a wait is a receive with a deadline ([`LIVENESS`], which
//! only guards against a hang), on what the fake saw ([`Server`]), on the
//! connection's repaints ([`Woken`]), or on a test server's thread.
//!
//! The tests of the socket connect (`socket`), the server's stop (`stop`),
//! how a connection ends (`ends`) and its flush (`flush`) are in their own
//! files.

mod ends;
mod flush;
mod socket;
mod stop;

use super::connect::connect_or_start_at;
use super::server_process::{SERVER_NAME, ServerProcess, stop_process};
use super::threads::handshake;
use super::transport::{RecvHalf, SendHalf, SharedStream};
use super::*;
use jetty_platform::Stream;
use jetty_protocol::{FrameReader, MAX_HANDSHAKE_FRAME, PROTO_VERSION, write_msg};
use std::cell::{Cell, RefCell};
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::Instant;

/// The upper bound of every wait: generous, so a loaded machine does not
/// fail a test; no test relies on it for timing.
const LIVENESS: Duration = Duration::from_secs(10);

/// What the scripted server does at the reader's next receive.
type Step = io::Result<ServerMsg>;

/// What the fake saw, in order across its halves.
#[derive(Debug)]
enum Seen {
    /// A send that went through.
    Sent(ClientMsg),
    /// A send that failed with `BrokenPipe`.
    SendFailed,
    /// A send waiting for the send gate.
    SendWaiting,
    /// The reader took this message.
    Gave(ServerMsg),
    /// The transport was closed.
    Closed,
    /// The receiving half was let go: the reader returned.
    RxDropped,
    /// The sending half was let go.
    TxDropped,
}

/// A transport whose reader takes the steps the test's [`Server`] end
/// pushes, and which tells that end what it saw.
struct Fake {
    steps: Receiver<Step>,
    /// Pushes end of stream when the transport is closed, as a socket's
    /// reads end at a shutdown.
    hangup: Sender<Step>,
    log: Sender<Seen>,
    /// How many sends succeed; every later one fails with `BrokenPipe`.
    sends_ok: usize,
    /// Sends after the first `n` wait until the gate opens.
    send_gate: Option<(usize, Arc<Gate>)>,
    /// How many receives the reader started.
    recvs: Arc<AtomicUsize>,
}

/// The test's end of a [`Fake`]: the steps its reader takes next, and what
/// it saw.
struct Server {
    steps: Sender<Step>,
    log: Receiver<Seen>,
    recvs: Arc<AtomicUsize>,
}

/// A fake whose reader takes `script` first, and the test's end of it.
fn scripted(script: Vec<Step>) -> (Fake, Server) {
    let (steps_tx, steps) = unbounded();
    for step in script {
        steps_tx.send(step).expect("the fake's steps");
    }
    let (log_tx, log) = unbounded();
    let recvs = Arc::new(AtomicUsize::new(0));
    let fake = Fake {
        steps,
        hangup: steps_tx.clone(),
        log: log_tx,
        sends_ok: usize::MAX,
        send_gate: None,
        recvs: Arc::clone(&recvs),
    };
    (
        fake,
        Server {
            steps: steps_tx,
            log,
            recvs,
        },
    )
}

impl Server {
    /// The reader takes `step` after what it was given before.
    fn push(&self, step: Step) {
        // A reader already gone takes nothing more.
        let _ = self.steps.send(step);
    }

    /// The next thing the fake saw.
    fn next(&self) -> Seen {
        self.log
            .recv_deadline(Instant::now() + LIVENESS)
            .expect("the fake saw nothing more")
    }

    /// Waits until the fake sees something `pick` takes, and returns it;
    /// what it saw before is dropped.
    fn wait<T>(&self, what: &str, mut pick: impl FnMut(Seen) -> Option<T>) -> T {
        let deadline = Instant::now() + LIVENESS;
        loop {
            match self.log.recv_deadline(deadline) {
                Ok(seen) => {
                    if let Some(v) = pick(seen) {
                        return v;
                    }
                }
                Err(e) => panic!("{what}: not seen ({e})"),
            }
        }
    }

    /// The next `n` messages sent, skipping the rest of what the fake saw.
    fn sent(&self, n: usize) -> Vec<ClientMsg> {
        (0..n)
            .map(|_| {
                self.wait(
                    "a send",
                    |s| if let Seen::Sent(m) = s { Some(m) } else { None },
                )
            })
            .collect()
    }

    /// How many receives the reader started, including one still blocked.
    /// Not logged as [`Seen`], so the log's order is only the halves' traffic.
    fn recvs(&self) -> usize {
        self.recvs.load(Ordering::SeqCst)
    }

    /// Waits until the reader returned (it let go of its half).
    fn reader_done(&self) {
        self.wait("the reader returns", |s| {
            matches!(s, Seen::RxDropped).then_some(())
        });
    }

    /// Everything the fake saw until both halves were let go: the threads
    /// are done with the transport.
    fn until_released(&self) -> Vec<Seen> {
        let mut seen = Vec::new();
        let released = |seen: &[Seen]| {
            seen.iter().any(|s| matches!(s, Seen::RxDropped))
                && seen.iter().any(|s| matches!(s, Seen::TxDropped))
        };
        while !released(&seen) {
            seen.push(self.next());
        }
        seen
    }
}

impl Transport for Fake {
    type Rx = FakeRx;
    type Tx = FakeTx;

    fn split(self) -> (FakeRx, FakeTx, Arc<dyn Close>) {
        let closed = Arc::new(AtomicBool::new(false));
        let rx = FakeRx {
            steps: self.steps,
            log: self.log.clone(),
            recvs: self.recvs,
            closed: Arc::clone(&closed),
        };
        let tx = FakeTx {
            log: self.log.clone(),
            sends_ok: self.sends_ok,
            gate: self.send_gate,
            sends: 0,
        };
        let close = FakeClose {
            hangup: self.hangup,
            log: self.log,
            closed,
        };
        (rx, tx, Arc::new(close))
    }
}

struct FakeRx {
    steps: Receiver<Step>,
    log: Sender<Seen>,
    recvs: Arc<AtomicUsize>,
    /// Set by [`FakeClose`]: every receive after it is end of stream.
    closed: Arc<AtomicBool>,
}

impl RecvHalf for FakeRx {
    /// Blocks until the next step, as a socket's read does. Once the
    /// transport is closed it is end of stream, whatever steps remain; the
    /// close's wake-up step ends a receive already blocked.
    fn recv(&mut self) -> io::Result<ServerMsg> {
        self.recvs.fetch_add(1, Ordering::SeqCst);
        if self.closed.load(Ordering::SeqCst) {
            return eof();
        }
        let Ok(step) = self.steps.recv() else {
            return eof();
        };
        if self.closed.load(Ordering::SeqCst) {
            return eof();
        }
        if let Ok(m) = &step {
            let _ = self.log.send(Seen::Gave(m.clone()));
        }
        step
    }
}

impl Drop for FakeRx {
    fn drop(&mut self) {
        let _ = self.log.send(Seen::RxDropped);
    }
}

struct FakeTx {
    log: Sender<Seen>,
    sends_ok: usize,
    gate: Option<(usize, Arc<Gate>)>,
    sends: usize,
}

impl SendHalf for FakeTx {
    fn send(&mut self, m: &ClientMsg) -> io::Result<()> {
        self.sends += 1;
        if let Some((free, gate)) = &self.gate
            && self.sends > *free
        {
            let _ = self.log.send(Seen::SendWaiting);
            gate.wait();
        }
        if self.sends > self.sends_ok {
            let _ = self.log.send(Seen::SendFailed);
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        let _ = self.log.send(Seen::Sent(m.clone()));
        Ok(())
    }
}

impl Drop for FakeTx {
    fn drop(&mut self) {
        let _ = self.log.send(Seen::TxDropped);
    }
}

struct FakeClose {
    /// Wakes a receive blocked on the steps.
    hangup: Sender<Step>,
    log: Sender<Seen>,
    closed: Arc<AtomicBool>,
}

impl Close for FakeClose {
    /// Every receive after it is end of stream; calling it again does nothing more.
    fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.log.send(Seen::Closed);
        let _ = self.hangup.send(eof());
    }
}

/// A gate sends wait on until the test opens it.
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

/// The connection's repaints, which follow every state change and message.
struct Woken(Receiver<()>);

/// A repaint callback, and the test's end of it.
fn woken() -> (Box<dyn Fn() + Send>, Woken) {
    let (tx, rx) = unbounded();
    (
        Box::new(move || {
            let _ = tx.send(());
        }),
        Woken(rx),
    )
}

impl Woken {
    /// Waits until the connection's state satisfies `ok`.
    fn wait_for(&self, c: &Connection, what: &str, ok: impl Fn(&ConnState) -> bool) {
        let deadline = Instant::now() + LIVENESS;
        while !ok(&c.state()) {
            assert!(
                self.0.recv_deadline(deadline).is_ok(),
                "timed out waiting for {what}; state {:?}",
                c.state()
            );
        }
    }

    /// Waits until `cond` holds, looking again after each repaint.
    fn until(&self, what: &str, cond: impl Fn() -> bool) {
        let deadline = Instant::now() + LIVENESS;
        while !cond() {
            assert!(
                self.0.recv_deadline(deadline).is_ok(),
                "timed out waiting for {what}"
            );
        }
    }

    /// Waits for the next message the connection hands up.
    fn next_msg(&self, c: &Connection) -> ServerMsg {
        let deadline = Instant::now() + LIVENESS;
        loop {
            match c.try_iter().next() {
                Some(Incoming::Msg(m)) => return m,
                Some(Incoming::End(state)) => panic!("the connection ended first: {state:?}"),
                None => {}
            }
            assert!(
                self.0.recv_deadline(deadline).is_ok(),
                "no message arrived; state {:?}",
                c.state()
            );
        }
    }
}

/// A connection over `fake`, attached by default, and its repaints.
fn open(fake: Fake) -> (Connection, Woken) {
    let (repaint, woken) = woken();
    let c = Connection::new(fake, AttachTo::Default, None, ClientEnv::default(), repaint)
        .expect("the connection's threads");
    (c, woken)
}

fn welcome() -> ServerMsg {
    ServerMsg::Welcome {
        proto: PROTO_VERSION,
        server_version: "0.1.0".into(),
    }
}

fn eof() -> Step {
    Err(io::ErrorKind::UnexpectedEof.into())
}

fn notice(text: &str) -> ServerMsg {
    ServerMsg::notice(text)
}

fn no_trace() -> Arc<FrameStamps> {
    Arc::new(FrameStamps::new(false))
}

/// What a window asks a connect for: `attach`, waking `repaint`.
fn request(attach: AttachTo, repaint: Box<dyn Fn() + Send>) -> ConnectRequest {
    ConnectRequest {
        attach,
        launch: None,
        env: ClientEnv::default(),
        repaint,
        trace: no_trace(),
        start: ServerStart::IfNoneAnswers,
    }
}

/// A wait between connect tries that must not come: the server listens.
fn no_wait(_: Duration) {
    panic!("no wait: the server already listens");
}

#[test]
fn hello_goes_first_and_welcome_makes_the_connection_ready() {
    let (fake, server) = scripted(vec![Ok(welcome())]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    let sent = server.sent(3);
    assert!(matches!(sent[0], ClientMsg::Hello { proto, .. } if proto == PROTO_VERSION));
    assert!(matches!(sent[1], ClientMsg::Attach { .. }));
    assert!(matches!(sent[2], ClientMsg::Pace { .. }));
}

/// A window queues messages before `Welcome` arrives: none is written before it, and then they follow `Attach`,
/// in order (`Attach` itself waits for the `Welcome`).
#[test]
fn messages_queued_before_welcome_follow_attach_in_order() {
    let (fake, server) = scripted(vec![]);
    let (c, woken) = open(fake);
    let (first, second) = (
        ClientMsg::Pace { refresh_hz: 30.0 },
        ClientMsg::Pace { refresh_hz: 60.0 },
    );
    c.send(first.clone());
    c.send(second.clone());
    let handshake = server.next();
    assert!(
        matches!(handshake, Seen::Sent(ClientMsg::Hello { .. })),
        "{handshake:?}"
    );
    assert_eq!(c.state(), ConnState::Connecting);
    server.push(Ok(welcome()));
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    // Nothing is written before Welcome: the next thing the fake sees is the reader taking it.
    let after: Vec<Seen> = (0..4).map(|_| server.next()).collect();
    assert!(
        matches!(
            after.as_slice(),
            [
                Seen::Gave(ServerMsg::Welcome { .. }),
                Seen::Sent(ClientMsg::Attach { .. }),
                Seen::Sent(a),
                Seen::Sent(b)
            ] if *a == first && *b == second
        ),
        "{after:?}"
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
    let (fake, _server) = scripted(vec![Ok(msg)]);
    let (mut rx, mut tx, _close) = fake.split();
    let (incoming, taken) = unbounded();
    assert!(handshake(
        &mut rx,
        &mut tx,
        &shared,
        &incoming,
        test_hello(),
        &[PROTO_VERSION, older]
    ));
    assert_eq!(*lock(&shared.state), ConnState::Ready);
    assert_eq!(shared.proto(), Some(older));
    assert!(taken.is_empty(), "no end");
}

#[test]
fn welcome_at_an_unsupported_version_is_incompatible() {
    let shared = Shared::new();
    let msg = ServerMsg::Welcome {
        proto: PROTO_VERSION - 1,
        server_version: "0.9.0".into(),
    };
    let (fake, _server) = scripted(vec![Ok(msg)]);
    let (mut rx, mut tx, _close) = fake.split();
    let (incoming, taken) = unbounded();
    assert!(!handshake(
        &mut rx,
        &mut tx,
        &shared,
        &incoming,
        test_hello(),
        &[PROTO_VERSION]
    ));
    assert!(matches!(
        *lock(&shared.state),
        ConnState::Incompatible { .. }
    ));
    assert_eq!(shared.proto(), None);
    // The end is queued with the state.
    assert!(matches!(
        taken.try_iter().collect::<Vec<_>>().as_slice(),
        [Incoming::End(ConnState::Incompatible { .. })]
    ));
}

/// The server refused and closed before `Hello` was written: the window
/// shows the refusal, not a hang-up.
#[test]
fn a_refusal_behind_a_failed_write_is_incompatible() {
    let msg = ServerMsg::Incompatible {
        server_proto: PROTO_VERSION + 1,
        server_version: "9.9.9".into(),
    };
    let (mut fake, _server) = scripted(vec![Ok(msg), eof()]);
    fake.sends_ok = 0;
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Incompatible", |s| {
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
    let (fake, _server) = scripted(vec![Ok(notice("early")), Ok(welcome())]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
    assert_eq!(
        c.try_iter().collect::<Vec<_>>(),
        [Incoming::End(ConnState::ServerGone)],
        "nothing reaches the UI but the end"
    );

    let (fake, _server) = scripted(vec![Ok(welcome()), Ok(welcome())]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
}

#[test]
fn proto_is_none_before_welcome() {
    let (fake, _server) = scripted(vec![]);
    let (c, _woken) = open(fake);
    assert_eq!(c.proto(), None);
}

#[test]
fn attach_follows_hello() {
    let to = AttachTo::Workspace(5.into());
    let (fake, server) = scripted(vec![Ok(welcome())]);
    let (repaint, woken) = woken();
    let c = Connection::new(fake, to.clone(), None, ClientEnv::default(), repaint).unwrap();
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    let sent = server.sent(2);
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
    let (fake, server) = scripted(vec![Ok(welcome())]);
    let (repaint, woken) = woken();
    let c = Connection::new(
        fake,
        to.clone(),
        Some(launch.clone()),
        ClientEnv::default(),
        repaint,
    )
    .unwrap();
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    let sent = server.sent(2);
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
    let (fake, server) = scripted(vec![Ok(welcome())]);
    let (repaint, woken) = woken();
    let c = Connection::new(fake, AttachTo::Default, None, env.clone(), repaint).unwrap();
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    let sent = server.sent(2);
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
    update.row_starts = Some(vec![jetty_protocol::Pos::default()]);
    let (fake, _server) = scripted(vec![Ok(welcome()), Ok(ServerMsg::TermUpdate(update))]);
    let trace = Arc::new(FrameStamps::new(true));
    let before = jetty_platform::monotonic_ns();
    let (repaint, woken) = woken();
    let c = Connection::traced(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        repaint,
        Arc::clone(&trace),
    )
    .unwrap();
    woken.next_msg(&c);
    let received = trace.drawn(3).expect("the update was stamped");
    assert!((before..=jetty_platform::monotonic_ns()).contains(&received));
}

#[test]
fn client_reports_server_gone() {
    let (fake, _server) = scripted(vec![Ok(welcome()), eof()]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
}

#[test]
fn incompatible_server_state() {
    let msg = ServerMsg::Incompatible {
        server_proto: PROTO_VERSION + 1,
        server_version: "9.9.9".into(),
    };
    // The server hangs up after refusing; that must not read as "gone".
    let (fake, server) = scripted(vec![Ok(msg), eof()]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Incompatible", |s| {
        matches!(s, ConnState::Incompatible { .. })
    });
    // The reader is done: nothing later can change the state.
    server.reader_done();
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
    let (fake, _server) = scripted(vec![Ok(msg), eof()]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Incompatible", |s| {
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
    let (fake, _server) = scripted(vec![]);
    let (c, _woken) = open(fake);
    assert!(matches!(
        c.stop_server(Duration::from_millis(10)),
        Err(StopError::Unsupported)
    ));
}

#[test]
fn welcome_with_another_protocol_version_is_incompatible() {
    let msg = ServerMsg::Welcome {
        proto: PROTO_VERSION + 1,
        server_version: "9.9.9".into(),
    };
    let (fake, _server) = scripted(vec![Ok(msg)]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Incompatible", |s| {
        matches!(s, ConnState::Incompatible { .. })
    });
}

/// The reader blocks with no timeout once welcomed; dropping the connection closes the transport, and the close is
/// what wakes it: the threads let go of the transport at once, after the one receive that took `Welcome` and the
/// one the close woke.
#[test]
fn close_wakes_a_blocked_reader() {
    let (fake, server) = scripted(vec![Ok(welcome())]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    drop(c);
    server.until_released();
    assert_eq!(server.recvs(), 2, "the Welcome's receive and the woken one");
}

impl Connection {
    /// A Ready connection over a [`Fake`] whose sends after the handshake's (`Hello`, `Attach`) wait at a [`Gate`],
    /// so what it queues is never written; and what opens the gate. For a test of a window's exit, which waits on
    /// the writer.
    pub(crate) fn stuck_writer_for_test() -> (Connection, impl FnOnce()) {
        let (mut fake, _server) = scripted(vec![Ok(welcome())]);
        let gate = Arc::new(Gate::default());
        fake.send_gate = Some((2, Arc::clone(&gate)));
        let (c, woken) = open(fake);
        woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
        (c, move || gate.open())
    }
}
