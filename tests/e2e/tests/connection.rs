//! `jetty-ui`'s connection against a real server: the handshake, messages
//! both ways, the `Sync` barrier, and the end of a connection.

use std::os::unix::net::UnixListener;
use std::thread;

use jetty_e2e::{Server, connect, connect_tapped, connect_to, wait_for, wait_tapped, wait_until};
use jetty_protocol::{
    AttachTo, ClientMsg, FrameReader, PROTO_VERSION, Pos, ScreenView, ServerMsg, SpanKind,
    TerminalId, WireText, WorkspaceView, write_msg,
};
use jetty_pty::testing::TerminalScript;
use jetty_ui::{ConnState, Connection, SocketTransport};

/// The focused terminal of `w`'s active tab, once it has one.
fn focused(w: &WorkspaceView) -> Option<TerminalId> {
    let tab = usize::try_from(w.active_tab).ok()?;
    w.tabs.get(tab).map(|t| t.focused)
}

/// Picks the first workspace view's focused terminal.
fn workspace_terminal(m: &ServerMsg) -> Option<TerminalId> {
    match m {
        ServerMsg::Workspace(w) => focused(w),
        _ => None,
    }
}

/// A window attached to a new workspace, and its terminal.
fn attached(server: &Server) -> (Connection<SocketTransport>, TerminalId) {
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
        .terminal(jetty_core::TerminalId::from(term.0))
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
            .terminal(jetty_core::TerminalId::from(term.0))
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

#[test]
fn sync_is_answered_in_order() {
    let server = Server::start();
    let (conn, tapped) = connect_tapped(&server, AttachTo::Default);
    let term = wait_tapped(
        &tapped,
        "a workspace view with a terminal",
        workspace_terminal,
    );
    let span = |request| ClientMsg::Span {
        term,
        request,
        at: Pos::new(ScreenView::Primary, 0, 0),
        kind: SpanKind::Word,
        word_chars: WireText::cut(""),
    };
    // Each query is answered with exactly one `Span`; each `Synced` follows the answers of the queries before it.
    conn.send(span(1));
    conn.send(ClientMsg::Sync { id: 1 });
    conn.send(span(2));
    conn.send(ClientMsg::Sync { id: 2 });
    let mut order = Vec::new();
    wait_tapped(&tapped, "Synced 2", |m| {
        match m {
            ServerMsg::Span { request, .. } => order.push(format!("span {request}")),
            ServerMsg::Synced { id } => order.push(format!("synced {id}")),
            _ => {}
        }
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

#[test]
fn the_connection_ends_when_the_server_exits() {
    let server = Server::start();
    let (conn, _term) = attached(&server);
    // Ending the server tells every window `WindowClosed` on its way out (`run_with_shutdown`).
    drop(server);
    wait_until("the connection ends", || conn.state() != ConnState::Ready);
    assert_eq!(conn.state(), ConnState::Closed);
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
