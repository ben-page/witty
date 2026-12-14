//! The connection's tests: the scripted [`Fake`] transport, the handshake,
//! the threads, the server's process, and connecting over a real socket.
//!
//! No test sleeps: a wait is a receive with a deadline ([`LIVENESS`], which
//! only guards against a hang), on what the fake saw ([`Server`]), on the
//! connection's repaints ([`Woken`]), or on a test server's thread.

use super::connect::connect_or_start_at;
use super::server_process::{SERVER_NAME, ServerProcess, stop_process};
use super::threads::handshake;
use super::transport::{RecvHalf, SendHalf, SharedStream};
use super::*;
use crossbeam_channel::RecvTimeoutError;
use jetty_platform::Stream;
use jetty_protocol::{FrameReader, MAX_HANDSHAKE_FRAME, PROTO_VERSION, write_msg};
use std::cell::{Cell, RefCell};
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::time::Instant;

/// The upper bound of every wait: generous, so a loaded machine does not
/// fail a test; no test relies on it for timing.
const LIVENESS: Duration = Duration::from_secs(10);

/// What the scripted server does at the reader's next receive.
type Step = io::Result<Option<ServerMsg>>;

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
}

/// The test's end of a [`Fake`]: the steps its reader takes next, and what
/// it saw.
struct Server {
    steps: Sender<Step>,
    log: Receiver<Seen>,
}

/// A fake whose reader takes `script` first, and the test's end of it.
fn scripted(script: Vec<Step>) -> (Fake, Server) {
    let (steps_tx, steps) = unbounded();
    for step in script {
        steps_tx.send(step).expect("the fake's steps");
    }
    let (log_tx, log) = unbounded();
    let fake = Fake {
        steps,
        hangup: steps_tx.clone(),
        log: log_tx,
        sends_ok: usize::MAX,
        send_gate: None,
    };
    (
        fake,
        Server {
            steps: steps_tx,
            log,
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
            .recv_timeout(LIVENESS)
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
        let rx = FakeRx {
            steps: self.steps,
            log: self.log.clone(),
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
        };
        (rx, tx, Arc::new(close))
    }
}

struct FakeRx {
    steps: Receiver<Step>,
    log: Sender<Seen>,
}

impl RecvHalf for FakeRx {
    fn recv_timeout(&mut self, d: Duration) -> io::Result<Option<ServerMsg>> {
        match self.steps.recv_timeout(d) {
            Ok(step) => {
                if let Ok(Some(m)) = &step {
                    let _ = self.log.send(Seen::Gave(m.clone()));
                }
                step
            }
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => eof(),
        }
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
    hangup: Sender<Step>,
    log: Sender<Seen>,
}

impl Close for FakeClose {
    fn close(&self) {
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

fn eof() -> io::Result<Option<ServerMsg>> {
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
    let (fake, server) = scripted(vec![Ok(Some(welcome()))]);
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
    server.push(Ok(Some(welcome())));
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
    let (fake, _server) = scripted(vec![Ok(Some(msg))]);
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
    let (fake, _server) = scripted(vec![Ok(Some(msg))]);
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
    let (mut fake, _server) = scripted(vec![Ok(Some(msg)), eof()]);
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
    let (fake, _server) = scripted(vec![Ok(Some(notice("early"))), Ok(Some(welcome()))]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
    assert_eq!(
        c.try_iter().collect::<Vec<_>>(),
        [Incoming::End(ConnState::ServerGone)],
        "nothing reaches the UI but the end"
    );

    let (fake, _server) = scripted(vec![Ok(Some(welcome())), Ok(Some(welcome()))]);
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
    let (fake, server) = scripted(vec![Ok(Some(welcome()))]);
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
    let (fake, server) = scripted(vec![Ok(Some(welcome()))]);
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
    let (fake, server) = scripted(vec![Ok(Some(welcome()))]);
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
    let (fake, _server) = scripted(vec![
        Ok(Some(welcome())),
        Ok(Some(ServerMsg::TermUpdate(update))),
    ]);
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
    let (fake, _server) = scripted(vec![Ok(Some(welcome())), eof()]);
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
    let (fake, server) = scripted(vec![Ok(Some(msg)), eof()]);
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
    let (fake, _server) = scripted(vec![Ok(Some(msg)), eof()]);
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

/// A child process killed and reaped on drop, so a failing test leaves
/// nothing running. Its standard input stays open, so a `read` in its
/// script waits until it is signalled.
struct ChildGuard(std::process::Child);

impl ChildGuard {
    fn id(&self) -> u32 {
        self.0.id()
    }

    /// Waits for the process to end and returns the signal that ended it.
    fn ended_by(&mut self) -> Option<i32> {
        self.0.wait().expect("wait for the child").signal()
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `sh -c script` and waits for its first output line, so the
/// script's traps are set before the test signals it.
fn ready_child(script: &str) -> (ChildGuard, ServerProcess) {
    use std::io::BufRead;
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg(script)
        .stdin(std::process::Stdio::piped())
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

/// `SIGTERM` and `SIGKILL` on Linux.
const SIGTERM: i32 = 15;
const SIGKILL: i32 = 9;

#[test]
fn stop_refuses_a_process_that_is_not_the_server() {
    let (_child, proc) = ready_child("echo ready; read x");
    assert!(matches!(
        stop_process(&proc, SERVER_NAME, Duration::from_millis(10)),
        Err(StopError::NotOurServer)
    ));
    assert!(!proc.pidfd.has_exited(), "a refused stop sends no signal");
}

#[test]
fn stop_sends_term_then_kill() {
    // Exits on SIGTERM.
    let (mut child, proc) = ready_child("echo ready; read x");
    let name = jetty_platform::process_name(child.id()).expect("name");
    stop_process(&proc, &name, Duration::from_secs(5)).expect("stopped by TERM");
    assert_eq!(child.ended_by(), Some(SIGTERM), "TERM alone stopped it");

    // Ignores SIGTERM: SIGKILL after the grace period.
    let (mut child, proc) = ready_child("trap '' TERM; echo ready; read x");
    let name = jetty_platform::process_name(child.id()).expect("name");
    stop_process(&proc, &name, Duration::from_millis(200)).expect("stopped by KILL");
    assert_eq!(
        child.ended_by(),
        Some(SIGKILL),
        "it outlived TERM and the grace period"
    );
    assert!(proc.pidfd.has_exited());
}

#[test]
fn welcome_with_another_protocol_version_is_incompatible() {
    let msg = ServerMsg::Welcome {
        proto: PROTO_VERSION + 1,
        server_version: "9.9.9".into(),
    };
    let (fake, _server) = scripted(vec![Ok(Some(msg))]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Incompatible", |s| {
        matches!(s, ConnState::Incompatible { .. })
    });
}

#[test]
fn window_closed_is_not_server_gone() {
    let (fake, server) = scripted(vec![
        Ok(Some(welcome())),
        Ok(Some(notice("bye"))),
        Ok(Some(ServerMsg::WindowClosed)),
        eof(),
    ]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Closed", |s| *s == ConnState::Closed);
    // The reader is done: the end of stream after `WindowClosed` changed nothing.
    server.reader_done();
    assert_eq!(c.state(), ConnState::Closed);
    // Messages before WindowClosed were delivered, then the end.
    assert_eq!(
        c.try_iter().collect::<Vec<_>>(),
        vec![
            Incoming::Msg(notice("bye")),
            Incoming::End(ConnState::Closed)
        ]
    );
}

/// Everything the connection hands up until its end, which is last: once
/// the reader returned, nothing follows it.
fn until_end(c: &Connection, server: &Server) -> Vec<Incoming> {
    let deadline = Instant::now() + LIVENESS;
    let mut got = Vec::new();
    while !matches!(got.last(), Some(Incoming::End(_))) {
        match c.incoming.recv_deadline(deadline) {
            Ok(item) => got.push(item),
            Err(e) => panic!("no end after {got:?} ({e}); state {:?}", c.state()),
        }
    }
    server.reader_done();
    let after: Vec<Incoming> = c.try_iter().collect();
    assert!(after.is_empty(), "after the end: {after:?}");
    got
}

/// The end is the last item handed up, after every message the reader took
/// before it, however the connection ends.
#[test]
fn the_end_state_follows_every_message_before_it() {
    let open_window = ServerMsg::OpenWindow {
        workspace: 7.into(),
    };
    let mut bad = jetty_protocol::TermUpdate::default();
    bad.cols = 0;
    bad.rows = 24;
    let refusal = ServerMsg::Incompatible {
        server_proto: PROTO_VERSION + 1,
        server_version: "9.9.9".into(),
    };
    let cases: Vec<(&str, Vec<Step>, Vec<Incoming>)> = vec![
        (
            "WindowClosed straight after OpenWindow",
            vec![
                Ok(Some(welcome())),
                Ok(Some(open_window.clone())),
                Ok(Some(ServerMsg::WindowClosed)),
                Ok(Some(notice("after"))),
            ],
            vec![
                Incoming::Msg(open_window.clone()),
                Incoming::End(ConnState::Closed),
            ],
        ),
        (
            "a bad message after a good one",
            vec![
                Ok(Some(welcome())),
                Ok(Some(notice("good"))),
                Ok(Some(ServerMsg::TermUpdate(bad))),
                Ok(Some(notice("after"))),
            ],
            vec![
                Incoming::Msg(notice("good")),
                Incoming::End(ConnState::ServerGone),
            ],
        ),
        (
            "end of stream",
            vec![Ok(Some(welcome())), Ok(Some(notice("last"))), eof()],
            vec![
                Incoming::Msg(notice("last")),
                Incoming::End(ConnState::ServerGone),
            ],
        ),
        (
            "HandedOff",
            vec![
                Ok(Some(welcome())),
                Ok(Some(notice("first"))),
                Ok(Some(ServerMsg::HandedOff)),
            ],
            vec![
                Incoming::Msg(notice("first")),
                Incoming::End(ConnState::HandedOff),
            ],
        ),
        (
            "a refused handshake",
            vec![Ok(Some(refusal)), eof()],
            vec![Incoming::End(ConnState::Incompatible {
                server_version: "9.9.9".into(),
                server_proto: PROTO_VERSION + 1,
            })],
        ),
    ];
    for (what, script, want) in cases {
        let (fake, server) = scripted(script);
        let (c, _woken) = open(fake);
        assert_eq!(until_end(&c, &server), want, "{what}");
    }

    // A write error before WindowClosed: the end is still the server's, after what came first.
    let (mut fake, server) = scripted(vec![Ok(Some(welcome())), Ok(Some(notice("first")))]);
    fake.sends_ok = 2;
    let (c, _woken) = open(fake);
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    server.wait("the writer's send fails", |s| {
        matches!(s, Seen::SendFailed).then_some(())
    });
    server.push(Ok(Some(ServerMsg::WindowClosed)));
    assert_eq!(
        until_end(&c, &server),
        [
            Incoming::Msg(notice("first")),
            Incoming::End(ConnState::Closed)
        ],
        "a write error before WindowClosed"
    );
}

#[test]
fn write_error_does_not_preempt_window_closed() {
    // The server wrote WindowClosed and hung up; our send (after the
    // handshake's two) hits a broken pipe before the reader gets to the
    // buffered message.
    let (mut fake, server) = scripted(vec![Ok(Some(welcome()))]);
    fake.sends_ok = 2;
    let (c, woken) = open(fake);
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    server.wait("the writer's send fails", |s| {
        matches!(s, Seen::SendFailed).then_some(())
    });
    assert_ne!(c.state(), ConnState::ServerGone, "writer must not classify");
    server.push(Ok(Some(ServerMsg::WindowClosed)));
    woken.wait_for(&c, "Closed", |s| *s == ConnState::Closed);
}

#[test]
fn write_error_then_eof_is_server_gone() {
    let (mut fake, _server) = scripted(vec![Ok(Some(welcome())), eof()]);
    fake.sends_ok = 0;
    let (c, woken) = open(fake);
    woken.wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
}

#[test]
fn invalid_server_message_is_server_gone() {
    let mut bad = jetty_protocol::TermUpdate::default();
    bad.cols = 0;
    bad.rows = 24;
    let (fake, _server) = scripted(vec![
        Ok(Some(welcome())),
        Ok(Some(ServerMsg::TermUpdate(bad))),
        Ok(Some(notice("after"))),
    ]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "ServerGone", |s| *s == ConnState::ServerGone);
    // Nothing from or after the invalid message reaches the UI: only the end.
    assert_eq!(
        c.try_iter().collect::<Vec<_>>(),
        [Incoming::End(ConnState::ServerGone)]
    );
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
        let (fake, server) = scripted(vec![ending]);
        let (c, woken) = open(fake);
        // Queued while connecting, or dropped once the reader ended: never
        // written either way.
        c.send(ClientMsg::Pace { refresh_hz: 30.0 });
        woken.wait_for(&c, what, |s| {
            !matches!(s, ConnState::Connecting | ConnState::Ready)
        });
        // The reader closed the transport, and both threads let go of it.
        let seen = server.until_released();
        let closes = seen.iter().filter(|s| matches!(s, Seen::Closed)).count();
        assert_eq!(closes, 1, "{what}: {seen:?}");
        c.send(ClientMsg::Pace { refresh_hz: 60.0 });
        // The handshake wrote `Hello` and read the refused answer, so no `Attach`;
        // nothing queued, before or after the end, is written.
        let sent: Vec<&ClientMsg> = seen
            .iter()
            .filter_map(|s| if let Seen::Sent(m) = s { Some(m) } else { None })
            .collect();
        assert!(
            matches!(sent.as_slice(), [ClientMsg::Hello { .. }]),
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
    assert_eq!(
        got,
        [
            Incoming::Msg(notice("before")),
            Incoming::End(ConnState::ServerGone)
        ]
    );
    // `WindowClosed` ends it in-band: what follows is dropped too.
    let (c, peer) = Connection::pair();
    peer.ready(PROTO_VERSION);
    peer.deliver(ServerMsg::WindowClosed);
    peer.deliver(notice("after"));
    assert_eq!(c.state(), ConnState::Closed);
    assert_eq!(
        c.try_iter().collect::<Vec<_>>(),
        [Incoming::End(ConnState::Closed)]
    );
}

#[test]
fn a_send_while_ready_is_written() {
    let (fake, server) = scripted(vec![Ok(Some(welcome()))]);
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    server.wait("the send reaches the transport", |s| {
        matches!(s, Seen::Sent(m) if m == ClientMsg::Pace { refresh_hz: 60.0 }).then_some(())
    });
}

#[test]
fn messages_arrive_in_order_and_each_requests_a_repaint() {
    let (fake, _server) = scripted(vec![
        Ok(Some(welcome())),
        Ok(Some(notice("one"))),
        Ok(Some(notice("two"))),
    ]);
    let count = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&count);
    let (wake, woken) = woken();
    let c = Connection::new(
        fake,
        AttachTo::Default,
        None,
        ClientEnv::default(),
        Box::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            wake();
        }),
    )
    .unwrap();
    let got = vec![woken.next_msg(&c), woken.next_msg(&c)];
    assert_eq!(got, vec![notice("one"), notice("two")]);
    // The repaint for a message follows its delivery: wait for the third.
    woken.until("welcome and two messages", || {
        count.load(Ordering::SeqCst) >= 3
    });
}

#[test]
fn send_does_not_block_on_a_slow_transport() {
    let (mut fake, server) = scripted(vec![Ok(Some(welcome()))]);
    let gate = Arc::new(Gate::default());
    // `Hello` and `Attach` go through; every later send waits for the gate.
    fake.send_gate = Some((2, Arc::clone(&gate)));
    let (c, woken) = open(fake);
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    c.send(ClientMsg::Pace { refresh_hz: 60.0 });
    server.wait("the writer waits in the transport", |s| {
        matches!(s, Seen::SendWaiting).then_some(())
    });
    // The sends run on a thread of their own, so one that blocks fails the
    // test instead of hanging it.
    let (done_tx, done) = bounded(1);
    thread::spawn(move || {
        for _ in 0..20 {
            c.send(ClientMsg::Pace { refresh_hz: 60.0 });
        }
        let _ = done_tx.send(c);
    });
    let c = done
        .recv_timeout(LIVENESS)
        .expect("send blocked while the transport's send waits");
    gate.open();
    drop(c);
}

#[test]
fn dropping_the_connection_stops_the_threads() {
    let (fake, server) = scripted(vec![]);
    let (c, _woken) = open(fake);
    drop(c);
    server.until_released();
}

/// Accepts one client on `listener` and serves its handshake in the server's order: reads `Hello`, writes `Welcome`,
/// then reads `Attach` (the client sends it only after an accepted `Welcome`).
fn accept_handshake(listener: &jetty_platform::Listener) -> (FrameReader<SharedStream>, AttachTo) {
    let stream: Stream = jetty_platform::accept(listener).expect("accept");
    let stream = Arc::new(stream);
    let mut reader = FrameReader::new(SharedStream(Arc::clone(&stream)));
    let mut read = || reader.read_msg::<ClientMsg>().expect("read").expect("msg");
    assert!(matches!(read(), ClientMsg::Hello { .. }));
    write_msg(&mut &*stream, &welcome()).expect("welcome");
    let ClientMsg::Attach { to, .. } = read() else {
        panic!("no Attach");
    };
    (reader, to)
}

/// A one-shot server: accepts one client, reads its handshake, answers
/// `Welcome`, closes the window, and reports the client's `Attach`.
fn serve_once(path: &Path) -> thread::JoinHandle<AttachTo> {
    let listener = jetty_platform::listen_at(path).expect("listen");
    thread::spawn(move || {
        let (reader, to) = accept_handshake(&listener);
        let stream = Arc::clone(&reader.get_ref().0);
        write_msg(&mut &*stream, &ServerMsg::WindowClosed).expect("closed");
        to
    })
}

#[test]
fn connects_to_a_running_server_without_starting_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let server = serve_once(&path);
    let (repaint, woken) = woken();
    let c = connect_or_start_at(
        &path,
        || panic!("must not start a server"),
        Duration::from_secs(1),
        &mut no_wait,
        request(AttachTo::Default, repaint),
    )
    .unwrap();
    woken.wait_for(&c, "Closed", |s| *s == ConnState::Closed);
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
        let (mut reader, _) = accept_handshake(&listener);
        let stream = Arc::clone(&reader.get_ref().0);
        let big = ServerMsg::SelectedText {
            text: jetty_protocol::WireText::cut(sent),
        };
        write_msg(&mut &*stream, &big).expect("big frame");
        // Keep the connection open until the client hangs up: it must not
        // have hung up on the frame.
        let _ = reader.read_msg::<ClientMsg>();
    });
    let (repaint, woken) = woken();
    let c = connect_or_start_at(
        &path,
        || panic!("must not start a server"),
        Duration::from_secs(1),
        &mut no_wait,
        request(AttachTo::Default, repaint),
    )
    .unwrap();
    let got = woken.next_msg(&c);
    assert!(matches!(got, ServerMsg::SelectedText { text: t } if t.as_str() == text));
    assert_eq!(c.state(), ConnState::Ready);
    drop(c);
    server.join().unwrap();
}

#[test]
fn starts_the_server_once_and_retries_until_it_listens() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let started = Cell::new(0);
    let waits = Cell::new(0);
    let server = RefCell::new(None);
    // The "server" comes up during the second wait between tries.
    let mut wait = |_| {
        waits.set(waits.get() + 1);
        if waits.get() == 2 {
            *server.borrow_mut() = Some(serve_once(&path));
        }
    };
    let (repaint, woken) = woken();
    let c = connect_or_start_at(
        &path,
        || {
            started.set(started.get() + 1);
            Ok(())
        },
        Duration::from_secs(3),
        &mut wait,
        request(AttachTo::Default, repaint),
    )
    .unwrap();
    woken.wait_for(&c, "Ready or Closed", |s| {
        matches!(s, ConnState::Ready | ConnState::Closed)
    });
    assert_eq!(started.get(), 1);
    assert_eq!(waits.get(), 2, "it tried again until the server listened");
    let handle = server.take().unwrap();
    handle.join().unwrap();
}

#[test]
fn an_overview_attach_that_starts_the_server_stays_an_overview() {
    // A running server: the window has no workspace.
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let server = serve_once(&path);
    let c = connect_or_start_at(
        &path,
        || panic!("must not start a server"),
        Duration::from_secs(1),
        &mut no_wait,
        request(AttachTo::Overview, Box::new(|| {})),
    )
    .unwrap();
    assert_eq!(server.join().unwrap(), AttachTo::Overview);
    assert_eq!(c.attach(), &AttachTo::Overview);
    drop(c);

    // No server: it is started, and the window still attaches with no
    // workspace (the empty window keeps the server, ADR-0035): no stray
    // shell.
    let path = dir.path().join("t.sock");
    let server = RefCell::new(None);
    let c = connect_or_start_at(
        &path,
        || {
            *server.borrow_mut() = Some(serve_once(&path));
            Ok(())
        },
        Duration::from_secs(3),
        &mut no_wait,
        request(AttachTo::Overview, Box::new(|| {})),
    )
    .unwrap();
    let handle = server.take().unwrap();
    assert_eq!(handle.join().unwrap(), AttachTo::Overview);
    assert_eq!(c.attach(), &AttachTo::Overview, "what the app reads");
    drop(c);
}

#[test]
fn gives_up_when_the_server_never_appears() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("none.sock");
    let mut waits = Vec::new();
    let r = connect_or_start_at(
        &path,
        || Ok(()),
        Duration::from_millis(300),
        &mut |d| waits.push(d),
        request(AttachTo::Default, Box::new(|| {})),
    );
    assert!(matches!(r, Err(UiError::Connect(_))));
    // It waited out the whole 300 ms between tries, doubling each wait, and no longer.
    let ms = Duration::from_millis;
    assert_eq!(waits, [ms(20), ms(40), ms(80), ms(160)]);
    assert_eq!(waits.iter().sum::<Duration>(), ms(300));
}

/// A window an upgrade relaunched (or the one that ran it) never starts a server: nobody listens between the older
/// server's release and the new one's bind, and a server started then would take the lock the new one needs. It
/// tries again for [`AWAIT_SERVER`], then gives up.
#[test]
fn a_connect_that_must_not_start_waits_for_a_server_and_starts_none() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("none.sock");
    let mut waited = Duration::ZERO;
    let r = connect_or_start_at(
        &path,
        || panic!("must not start a server"),
        Duration::from_millis(300),
        &mut |d| waited += d,
        ConnectRequest {
            start: ServerStart::Never,
            ..request(AttachTo::Default, Box::new(|| {}))
        },
    );
    assert!(matches!(r, Err(UiError::Connect(_))));
    // The whole bound, and no more than one wait past it.
    assert!(
        waited >= AWAIT_SERVER && waited < AWAIT_SERVER + Duration::from_millis(200),
        "{waited:?}"
    );
    assert_eq!(AWAIT_SERVER, Duration::from_secs(20));

    // The new server binds during the waits: the window connects to it.
    let waits = Cell::new(0);
    let server = RefCell::new(None);
    let mut wait = |_| {
        waits.set(waits.get() + 1);
        if waits.get() == 3 {
            *server.borrow_mut() = Some(serve_once(&path));
        }
    };
    let c = connect_or_start_at(
        &path,
        || panic!("must not start a server"),
        Duration::from_millis(300),
        &mut wait,
        ConnectRequest {
            start: ServerStart::Never,
            ..request(AttachTo::Workspace(4.into()), Box::new(|| {}))
        },
    )
    .unwrap();
    let handle = server.take().unwrap();
    assert_eq!(handle.join().unwrap(), AttachTo::Workspace(4.into()));
    drop(c);
}

#[test]
fn a_failing_start_is_reported() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("none.sock");
    let r = connect_or_start_at(
        &path,
        || Err(io::Error::other("no binary")),
        Duration::from_millis(300),
        &mut no_wait,
        request(AttachTo::Default, Box::new(|| {})),
    );
    assert!(matches!(r, Err(UiError::StartServer(_))));
}
