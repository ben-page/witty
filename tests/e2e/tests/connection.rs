//! `witty-ui`'s connection against a real server: the handshake, messages
//! both ways, the `Sync` barrier, the end of a connection, and the connect
//! that follows a handshake an exiting server cut.

use std::io::{self, Read};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use witty_e2e::{
    LIVENESS, Server, connect, connect_to, runtime_folder, wait_end, wait_for, wait_until,
};
use witty_protocol::{
    AttachTo, ClientEnv, ClientMsg, FrameReader, PROTO_VERSION, Pos, ScreenView, ServerMsg,
    SpanKind, TerminalId, WireText, WorkspaceView, write_msg,
};
use witty_pty::testing::TerminalScript;
use witty_ui::latency::FrameStamps;
use witty_ui::{ConnState, ConnectRequest, Connection, Incoming, ServerStart, connect_or_start_at};

/// The focused terminal of `w`'s active tab, once it has one.
fn focused(w: &WorkspaceView) -> Option<TerminalId> {
    let tab = usize::try_from(w.active_tab).ok()?;
    w.tabs.get(tab).and_then(witty_protocol::TabView::focused)
}

/// Picks the first workspace view's focused terminal.
fn workspace_terminal(m: &ServerMsg) -> Option<TerminalId> {
    match m {
        ServerMsg::Workspace(w) => focused(w),
        _ => None,
    }
}

/// A window attached to a new workspace, and its terminal.
fn attached(server: &Server) -> (Connection, TerminalId) {
    let conn = connect(server, AttachTo::Default);
    let term = wait_for(
        &conn,
        "a workspace view with a terminal",
        workspace_terminal,
    );
    (conn, term)
}

/// The script of terminal `term`.
fn script(server: &Server, term: TerminalId) -> TerminalScript {
    server
        .terminals()
        .terminal(witty_core::TerminalId::from(term.0))
        .expect("the window's terminal is a scripted one")
}

#[test]
fn a_window_attaches_and_is_ready() {
    let server = Server::start();
    let (conn, term) = attached(&server);
    assert_eq!(conn.state(), ConnState::Ready);
    assert_eq!(conn.proto(), Some(PROTO_VERSION));
    assert!(
        server
            .terminals()
            .terminal(witty_core::TerminalId::from(term.0))
            .is_some(),
        "the workspace's terminal was started on the scripted spawner"
    );
}

#[test]
fn typed_input_reaches_the_terminal() {
    let server = Server::start();
    let (conn, term) = attached(&server);
    let script = script(&server, term);
    conn.send(ClientMsg::Text {
        term,
        text: WireText::cut("echo typed\r"),
    });
    let mut written = Vec::new();
    wait_until("the typed text reaches the terminal", || {
        written.extend(script.take_written());
        written.len() >= b"echo typed\r".len()
    });
    assert_eq!(String::from_utf8_lossy(&written), "echo typed\r");
}

#[test]
fn scripted_output_reaches_the_window() {
    let server = Server::start();
    let (conn, term) = attached(&server);
    script(&server, term).output(b"printed by the program");
    let row = wait_for(&conn, "a TermUpdate with the printed row", |m| match m {
        ServerMsg::TermUpdate(u) if u.term == term => u.changed.iter().find_map(|r| {
            let text: String = r.runs.iter().map(|run| run.text.as_str()).collect();
            text.contains("printed by the program")
                .then_some((r.index, text))
        }),
        _ => None,
    });
    assert_eq!(row, (0, "printed by the program".to_owned()));
}

/// A word query about `term`'s top-left cell, numbered `request`.
fn span(term: TerminalId, request: u32) -> ClientMsg {
    ClientMsg::Span {
        term,
        request,
        at: Pos::new(ScreenView::Primary, 0, 0),
        kind: SpanKind::Word,
        word_chars: WireText::cut(""),
    }
}

/// Where a `Span` answer or a `Synced` stands in what the window took.
fn barrier_order(m: &ServerMsg) -> Option<String> {
    match m {
        ServerMsg::Span { request, .. } => Some(format!("span {request}")),
        ServerMsg::Synced { id } => Some(format!("synced {id}")),
        _ => None,
    }
}

#[test]
fn sync_is_answered_in_order() {
    let server = Server::start();
    let (conn, term) = attached(&server);
    // Each query is answered with exactly one `Span`; each `Synced` follows the answers of the queries before it.
    conn.send(span(term, 1));
    conn.send(ClientMsg::Sync { id: 1 });
    conn.send(span(term, 2));
    conn.send(ClientMsg::Sync { id: 2 });
    let mut order = Vec::new();
    wait_for(&conn, "Synced 2", |m| {
        order.extend(barrier_order(m));
        matches!(m, ServerMsg::Synced { id: 2 }).then_some(())
    });
    let at = |what: &str| {
        order
            .iter()
            .position(|o| o == what)
            .unwrap_or_else(|| panic!("{what} missing from {order:?}"))
    };
    assert!(at("span 1") < at("synced 1"), "{order:?}");
    assert!(at("synced 1") < at("synced 2"), "{order:?}");
    assert!(at("span 2") < at("synced 2"), "{order:?}");
    assert_eq!(order.len(), 4, "one answer each: {order:?}");
    assert_eq!(conn.state(), ConnState::Ready);
}

/// The server closes the window right behind a reply it owed it: the
/// window takes the reply before the end, which comes once, last. The
/// window's `Sync` goes just before the request that closes it (its only
/// terminal is closed, so its workspace and the window go): the server
/// queues the `Synced` before it handles that request, so it is on the wire
/// ahead of `WindowClosed`. (A query riding along is answered before its
/// `Synced`: `a_window_closed_behind_a_query_gets_its_answer_and_synced_first`.)
#[test]
fn a_window_the_server_closes_handles_what_came_first() {
    let server = Server::start();
    let (conn, term) = attached(&server);
    conn.send(ClientMsg::Sync { id: 1 });
    conn.send(ClientMsg::CloseTerminal { term });
    // Ask only for the state: once the reader met the end, everything before it is already queued for the window.
    wait_until("the server closes the window", || {
        conn.state() != ConnState::Ready
    });
    assert_eq!(conn.state(), ConnState::Closed);
    let got: Vec<Incoming> = conn.try_iter().collect();
    let synced = got
        .iter()
        .position(|i| matches!(i, Incoming::Msg(ServerMsg::Synced { id: 1 })));
    assert!(synced.is_some(), "the reply came first: {got:?}");
    assert_eq!(
        got.last(),
        Some(&Incoming::End(ConnState::Closed)),
        "the end is last"
    );
    let ends = got.iter().filter(|i| matches!(i, Incoming::End(_))).count();
    assert_eq!(ends, 1, "one end: {got:?}");
}

/// The server closes the window while a query waits for its terminal's
/// lock: the query's answer (empty, as it never ran) and the `Synced` behind
/// it come before the end, which comes once, last. The lock stands in for a
/// PTY reader feeding a long batch; closing the terminal takes no lock.
#[test]
fn a_window_closed_behind_a_query_gets_its_answer_and_synced_first() {
    let server = Server::start();
    let (conn, term) = attached(&server);
    let state = script(&server, term).shared();
    let guard = state
        .try_lock_for(Duration::from_secs(5))
        .expect("the terminal is free");
    conn.send(span(term, 1));
    conn.send(ClientMsg::Sync { id: 1 });
    conn.send(ClientMsg::CloseTerminal { term });
    wait_until("the server closes the window", || {
        conn.state() != ConnState::Ready
    });
    drop(guard);
    let got: Vec<Incoming> = conn.try_iter().collect();
    let order: Vec<String> = got
        .iter()
        .filter_map(|i| match i {
            Incoming::Msg(m) => barrier_order(m),
            Incoming::End(_) => None,
        })
        .collect();
    assert_eq!(order, ["span 1", "synced 1"], "{got:?}");
    assert_eq!(
        got.last(),
        Some(&Incoming::End(ConnState::Closed)),
        "the end is last"
    );
    let ends = got.iter().filter(|i| matches!(i, Incoming::End(_))).count();
    assert_eq!(ends, 1, "one end: {got:?}");
}

#[test]
fn the_connection_ends_when_the_server_exits() {
    let server = Server::start();
    let (conn, _term) = attached(&server);
    // Ending the server tells every window `WindowClosed` on its way out (`run_with_shutdown`).
    drop(server);
    let (_, end) = wait_end(&conn);
    assert_eq!(end, ConnState::Closed);
    assert_eq!(conn.state(), ConnState::Closed);
}

/// An exiting server says so before it closes the window (#85): the window's connection keeps it.
#[test]
fn the_server_says_it_exits_before_it_closes_the_window() {
    let server = Server::start();
    let (conn, _term) = attached(&server);
    assert!(!conn.server_exiting(), "nothing said yet");
    drop(server);
    let (_, end) = wait_end(&conn);
    assert_eq!(end, ConnState::Closed);
    assert!(conn.server_exiting(), "the server said it exits");
}

/// A window the server closes while it goes on (a second window keeps it) is not told the server exits.
#[test]
fn an_ordinary_close_does_not_say_the_server_exits() {
    let server = Server::start();
    let (first, term) = attached(&server);
    let (second, _) = attached(&server);
    first.send(ClientMsg::CloseTerminal { term });
    let (_, end) = wait_end(&first);
    assert_eq!(end, ConnState::Closed);
    assert!(!first.server_exiting(), "an ordinary close");
    assert_eq!(second.state(), ConnState::Ready, "the second window stays");
    assert!(!second.server_exiting());
}

#[test]
fn a_server_of_another_protocol_version_is_refused_with_its_reason() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let socket = dir.path().join("other.sock");
    let listener = UnixListener::bind(&socket).expect("listen");
    // A server that speaks the next protocol version: it reads the `Hello` and refuses it.
    let other = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let hello = FrameReader::new(&stream)
            .read_msg::<ClientMsg>()
            .expect("read the hello");
        let refusal = ServerMsg::Incompatible {
            server_proto: PROTO_VERSION + 1,
            server_version: "99.0.0".into(),
        };
        write_msg(&mut stream, &refusal).expect("write the refusal");
        (hello, stream)
    });
    let conn = connect_to(&socket, AttachTo::Default);
    wait_until("the handshake's outcome", || {
        conn.state() != ConnState::Connecting
    });
    let (hello, _stream) = other.join().expect("the other server's thread");
    assert!(
        matches!(hello, Some(ClientMsg::Hello { proto, .. }) if proto == PROTO_VERSION),
        "{hello:?}"
    );
    assert_eq!(
        conn.state(),
        ConnState::Incompatible {
            server_version: "99.0.0".to_owned(),
            server_proto: PROTO_VERSION + 1,
        }
    );
    assert_eq!(conn.proto(), None);
}

/// A window's connection to a server, held by the test between the two: nothing passes, in either direction, until
/// [`let_go`](Self::let_go). Dropping it closes both sides and joins its threads.
struct Relay {
    window: Arc<UnixStream>,
    server: Arc<UnixStream>,
    /// One for each direction, once let go.
    passing: Vec<thread::JoinHandle<()>>,
}

impl Relay {
    /// Takes the window that already connected to `listener` (so the accept does not wait), and connects on to the
    /// server at `server`.
    fn hold(listener: &UnixListener, server: &Path) -> Self {
        let (window, _) = listener.accept().expect("accept the window");
        let server = UnixStream::connect(server).expect("connect on to the server");
        Self {
            window: Arc::new(window),
            server: Arc::new(server),
            passing: Vec::new(),
        }
    }

    /// Whether the server has said nothing to the held window and not hung up on it: a read finds nothing yet. It never
    /// waits.
    fn server_is_waiting(&self) -> bool {
        self.server.set_nonblocking(true).expect("stop blocking");
        let read = (&*self.server).read(&mut [0u8; 1]);
        self.server.set_nonblocking(false).expect("block again");
        matches!(read, Err(e) if e.kind() == io::ErrorKind::WouldBlock)
    }

    /// Passes everything on from here, what waited first, and each side's hang-up to the other.
    fn let_go(&mut self) {
        for (from, to) in [(&self.window, &self.server), (&self.server, &self.window)] {
            let (from, to) = (Arc::clone(from), Arc::clone(to));
            self.passing.push(thread::spawn(move || {
                // An error is a side that hung up with bytes unread: an end like any other.
                let _ = io::copy(&mut &*from, &mut &*to);
                let _ = to.shutdown(Shutdown::Write);
            }));
        }
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        // Ends a copy still blocked on either side.
        let _ = self.window.shutdown(Shutdown::Both);
        let _ = self.server.shutdown(Shutdown::Both);
        for t in self.passing.drain(..) {
            let _ = t.join();
        }
    }
}

/// A server that decided to exit answers a window's `Hello` with no `Welcome`: it hangs up. The window's connection
/// then ends [`ConnState::ServerGone`] with no protocol version, which is what the window retries with
/// [`ServerStart::IfSocketGone`] (#655); as the server removed its socket file, that connect starts the next server.
#[test]
fn a_window_cut_by_an_exiting_server_starts_the_next_one() {
    let runtime = runtime_folder();
    let server = Server::start_in(Arc::clone(&runtime));
    let socket = server.socket().to_owned();
    let dir = tempfile::tempdir().expect("a temporary folder");
    let between = dir.path().join("relay.sock");
    let listener = UnixListener::bind(&between).expect("listen");
    let held = connect_to(&between, AttachTo::Default);
    let mut relay = Relay::hold(&listener, &socket);

    // The server accepts in order: once it welcomed this window, it has accepted the held one, whose `Hello` is in
    // the relay.
    let (quitting, _) = attached(&server);
    quitting.send(ClientMsg::QuitAll);
    let (_, end) = wait_end(&quitting);
    assert_eq!(end, ConnState::Closed);
    assert!(quitting.server_exiting(), "the server said it exits");
    wait_until("the server's socket file is gone", || !socket.exists());
    assert_eq!(held.state(), ConnState::Connecting, "nothing answered yet");
    assert!(
        relay.server_is_waiting(),
        "the server ended the held handshake before its `Hello` came"
    );

    relay.let_go();
    let (msgs, end) = wait_end(&held);
    assert_eq!(end, ConnState::ServerGone);
    assert_eq!(held.proto(), None, "cut before its `Welcome`");
    assert_eq!(msgs, [], "the server said nothing");

    let mut starts = 0;
    let mut next = None;
    let conn = connect_or_start_at(
        &socket,
        || {
            starts += 1;
            next = Some(Server::start_in(runtime));
            Ok(())
        },
        LIVENESS,
        &mut thread::sleep,
        ConnectRequest {
            attach: held.attach().clone(),
            launch: None,
            env: ClientEnv::default(),
            repaint: Box::new(|| {}),
            trace: Arc::new(FrameStamps::new(false)),
            start: ServerStart::IfSocketGone,
        },
    )
    .expect("connect to the next server");
    assert_eq!(starts, 1, "it started one server");
    let next = next.expect("the start ran");
    let term = wait_for(
        &conn,
        "a workspace view with a terminal",
        workspace_terminal,
    );
    assert_eq!(conn.state(), ConnState::Ready);
    // The next server's own terminal, not one of the server that exited.
    let _ = script(&next, term);
}
