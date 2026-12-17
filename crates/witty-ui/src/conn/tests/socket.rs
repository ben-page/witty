//! Connecting over a real socket: handshake, starting the server, giving up.

use super::*;

/// Accepts one client on `listener` and serves its handshake in the server's order: reads `Hello`, writes `Welcome`,
/// then reads `Attach` (the client sends it only after an accepted `Welcome`).
fn accept_handshake(listener: &witty_platform::Listener) -> (FrameReader<SharedStream>, AttachTo) {
    let stream: Stream = witty_platform::accept(listener).expect("accept");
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
    let listener = witty_platform::listen_at(path).expect("listen");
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
    let listener = witty_platform::listen_at(&path).expect("listen");
    let text = "a".repeat(MAX_HANDSHAKE_FRAME + 1024);
    let sent = text.clone();
    let server = thread::spawn(move || {
        let (mut reader, _) = accept_handshake(&listener);
        let stream = Arc::clone(&reader.get_ref().0);
        let big = ServerMsg::SelectedText {
            text: witty_protocol::WireText::cut(sent),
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

/// The socket transport, telling the test when its receiving half is let go: the reader thread returned.
struct Watched {
    socket: SocketTransport,
    reader_done: Sender<()>,
}

/// The socket's receiving half, which says so when it is let go.
struct WatchedRx {
    socket: <SocketTransport as Transport>::Rx,
    reader_done: Sender<()>,
}

impl Transport for Watched {
    type Rx = WatchedRx;
    type Tx = <SocketTransport as Transport>::Tx;

    fn split(self) -> (WatchedRx, Self::Tx, Arc<dyn Close>) {
        let (socket, tx, close) = self.socket.split();
        let rx = WatchedRx {
            socket,
            reader_done: self.reader_done,
        };
        (rx, tx, close)
    }
}

impl RecvHalf for WatchedRx {
    fn recv(&mut self) -> io::Result<ServerMsg> {
        self.socket.recv()
    }

    fn welcomed(&mut self) {
        self.socket.welcomed();
    }
}

impl Drop for WatchedRx {
    fn drop(&mut self) {
        let _ = self.reader_done.send(());
    }
}

/// The socket's reader blocks with no read timeout; dropping the connection shuts the socket down, which wakes it:
/// the reader thread returns, and the server sees the hang-up.
#[test]
fn the_socket_reader_wakes_when_the_connection_is_dropped() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let listener = witty_platform::listen_at(&path).expect("listen");
    let (read_tx, read) = bounded(1);
    let server = thread::spawn(move || {
        let (mut reader, _) = accept_handshake(&listener);
        // The client sends nothing after its handshake: this read ends when it hangs up.
        let _ = read_tx.send(reader.read_msg::<ClientMsg>());
    });
    let (reader_done, reader_returned) = bounded(1);
    let socket = SocketTransport::new(witty_platform::connect_at(&path).expect("connect"));
    let (repaint, woken) = woken();
    let c = Connection::new(
        Watched {
            socket,
            reader_done,
        },
        AttachTo::Default,
        None,
        ClientEnv::default(),
        repaint,
    )
    .expect("the connection's threads");
    woken.wait_for(&c, "Ready", |s| *s == ConnState::Ready);
    drop(c);
    reader_returned
        .recv_deadline(Instant::now() + LIVENESS)
        .expect("the reader thread did not return: the close did not wake it");
    let got = read
        .recv_deadline(Instant::now() + LIVENESS)
        .expect("the server saw no hang-up");
    assert!(matches!(got, Ok(None)), "{got:?}");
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

/// A request for `attach` that retries a cut before `Welcome` ([`ServerStart::IfSocketGone`]).
fn cut_retry(attach: AttachTo) -> ConnectRequest {
    ConnectRequest {
        start: ServerStart::IfSocketGone,
        ..request(attach, Box::new(|| {}))
    }
}

/// A clean exit removed the socket file: the retry starts a server at once, and connects to it.
#[test]
fn a_cut_retry_starts_a_server_once_the_socket_file_is_gone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    let starts = Cell::new(0);
    let server = RefCell::new(None);
    let c = connect_or_start_at(
        &path,
        || {
            starts.set(starts.get() + 1);
            *server.borrow_mut() = Some(serve_once(&path));
            Ok(())
        },
        Duration::from_secs(1),
        &mut no_wait,
        cut_retry(AttachTo::Workspace(4.into())),
    )
    .unwrap();
    assert_eq!(starts.get(), 1);
    let handle = server.take().unwrap();
    assert_eq!(handle.join().unwrap(), AttachTo::Workspace(4.into()));
    assert_eq!(c.attach(), &AttachTo::Workspace(4.into()));
    drop(c);
}

/// A socket file nobody listens on: what a crash leaves, and what an upgrade keeps between the older server's release
/// and the new one's bind. Dropping the listener leaves the file.
fn stale_socket(path: &Path) {
    drop(std::os::unix::net::UnixListener::bind(path).expect("bind"));
    assert!(path.exists(), "the stale socket file stays");
}

/// While the socket file stays the retry waits as [`ServerStart::Never`] does: once it is gone it starts a server; a
/// server that binds meanwhile (`listen_at` replaces the stale file) is connected to, and none is started.
#[test]
fn a_cut_retry_waits_while_a_stale_socket_file_remains() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    stale_socket(&path);
    let waits = Cell::new(0);
    let starts = Cell::new(0);
    let server = RefCell::new(None);
    let mut wait = |_| {
        waits.set(waits.get() + 1);
        if waits.get() == 3 {
            std::fs::remove_file(&path).expect("remove the socket file");
        }
    };
    let c = connect_or_start_at(
        &path,
        || {
            assert!(!path.exists(), "no start while the socket file exists");
            starts.set(starts.get() + 1);
            *server.borrow_mut() = Some(serve_once(&path));
            Ok(())
        },
        Duration::from_secs(1),
        &mut wait,
        cut_retry(AttachTo::Default),
    )
    .unwrap();
    assert_eq!(starts.get(), 1);
    assert!(waits.get() >= 3, "{}", waits.get());
    let handle = server.take().unwrap();
    assert_eq!(handle.join().unwrap(), AttachTo::Default);
    drop(c);

    // A new server binds over the stale file during the waits: the window connects to it.
    stale_socket(&path);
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
        Duration::from_secs(1),
        &mut wait,
        cut_retry(AttachTo::Overview),
    )
    .unwrap();
    let handle = server.take().unwrap();
    assert_eq!(handle.join().unwrap(), AttachTo::Overview);
    drop(c);
}

/// A stale socket file that stays: the retry gives up after [`AWAIT_SERVER`] of waits, having started nothing; the
/// window shows the banner, whose Reconnect starts a server.
#[test]
fn a_cut_retry_gives_up_while_the_stale_file_stays() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("s.sock");
    stale_socket(&path);
    let mut waited = Duration::ZERO;
    let r = connect_or_start_at(
        &path,
        || panic!("must not start a server"),
        Duration::from_secs(1),
        &mut |d| waited += d,
        cut_retry(AttachTo::Default),
    );
    assert!(matches!(r, Err(UiError::Connect(_))));
    // The whole bound, and no more than one wait past it.
    assert!(
        waited >= AWAIT_SERVER && waited < AWAIT_SERVER + Duration::from_millis(200),
        "{waited:?}"
    );
}
