//! Hostile or broken peers: silent and stuck clients, oversized values,
//! protocol mismatch.

#![allow(clippy::expect_used)]

mod common;

use std::io::Read;
use std::time::{Duration, Instant};

use common::{ClientOptions, LIVENESS, TestServer, active_terms, attach, leaves, send_hello};
use jetty_platform::{Stream, set_read_timeout, shutdown_stream};
use jetty_protocol::{
    AttachTo, ClientMsg, FrameReader, LaunchPlace, LaunchSpec, MAX_ARG, MAX_CLIENT_FRAME,
    MAX_HANDSHAKE_FRAME, MAX_INPUT, MAX_VERSION, PROTO_VERSION, Pos, PosRange, ServerMsg,
    TerminalId, WireText, WireVec, write_msg,
};
use jetty_server::ExitWaits;

#[test]
fn silent_client_does_not_block_others() {
    let server = TestServer::start();

    // Connected but never says Hello.
    let silent = server.raw_stream();
    let started = Instant::now();
    let (mut c, t) = attach(&server);
    let took = started.elapsed();
    // Handshakes run off the accept loop: this one completes well before the
    // silent client's 2 s handshake timeout.
    assert!(took < Duration::from_millis(1500), "attach took {took:?}");

    // Attached but never reads: its session thread stalls on its own socket.
    let stuck = server.connect_with(ClientOptions {
        read: false,
        ..ClientOptions::default()
    });
    let stuck_ws = stuck.workspace.clone().expect("stuck workspace");
    stuck.type_str(leaves(&stuck_ws.tabs[0])[0], "yes\n");

    c.type_str(t, "echo alive$((2*2))\n");
    c.wait_screen(t, "alive4");
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_workspace(|w| w.tabs.len() == 2);

    // The silent client is dropped after the handshake timeout.
    set_read_timeout(&silent, Some(LIVENESS)).expect("timeout");
    let mut buf = [0u8; 1];
    let n = (&silent).read(&mut buf).expect("closed, not timed out");
    assert_eq!(n, 0);
}

#[test]
fn oversized_resize_rejected_not_applied() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    c.wait_until("first update", |c| c.size_of(t).is_some());
    assert_eq!(c.size_of(t), Some((80, 24)));

    c.send(&ClientMsg::Resize {
        term: TerminalId::from(t),
        cols: 5000,
        rows: 24,
    });
    c.wait_until("notice", |c| !c.notices.is_empty());
    // The connection is kept and the size unchanged.
    c.type_str(t, "echo $((300+33))\n");
    c.wait_screen(t, "333");
    assert_eq!(c.size_of(t), Some((80, 24)));

    c.send(&ClientMsg::Resize {
        term: TerminalId::from(t),
        cols: 100,
        rows: 30,
    });
    c.wait_update(t, |u| u.cols == 100 && u.rows == 30);
}

/// `body` behind its length prefix: a frame a `ClientMsg` cannot hold.
fn frame(body: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(body.len())
        .expect("a test frame")
        .to_le_bytes()
        .to_vec();
    out.extend_from_slice(body);
    out
}

/// `n` as postcard writes an integer or a length: a varint.
fn varint(mut n: u64) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let low = u8::try_from(n & 0x7f).expect("seven bits");
        n >>= 7;
        if n == 0 {
            out.push(low);
            return out;
        }
        out.push(low | 0x80);
    }
}

/// The variant index `msg` encodes with (every index is under 128, so one byte).
fn index(msg: &ClientMsg) -> u8 {
    let mut bytes = Vec::new();
    write_msg(&mut bytes, msg).expect("encode");
    bytes[4]
}

/// A string as postcard writes it: its length, then its bytes.
fn text_bytes(s: &str) -> Vec<u8> {
    let mut out = varint(s.len() as u64);
    out.extend_from_slice(s.as_bytes());
    out
}

/// Every frame the server sends on `s` until it closes the connection.
fn read_to_end(s: &Stream) -> Vec<ServerMsg> {
    set_read_timeout(s, Some(LIVENESS)).expect("timeout");
    let mut reader = FrameReader::new(s);
    let mut got = Vec::new();
    while let Some(m) = reader
        .read_msg::<ServerMsg>()
        .expect("closed, not timed out")
    {
        got.push(m);
    }
    got
}

#[test]
fn an_over_cap_text_gets_a_notice_and_the_next_message_works() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    c.wait_until("first update", |c| c.size_of(t).is_some());

    // A `Text` one byte over its cap, in a frame well within the client frame cap: refused while it decodes.
    let text = ClientMsg::Text {
        term: TerminalId::from(t),
        text: WireText::default(),
    };
    let mut body = vec![index(&text)];
    body.extend(varint(t));
    body.extend(text_bytes(&"x".repeat(MAX_INPUT + 1)));
    c.send_raw(&frame(&body)).expect("send");
    c.wait_until("notice", |c| !c.notices.is_empty());
    assert_eq!(
        c.notices[0],
        format!(
            "ignored an invalid message: Text: text is {}, over the limit of {MAX_INPUT}",
            MAX_INPUT + 1
        )
    );

    // A NUL in a launch argument: no type refuses it, the validator does, with a notice too.
    let nul = LaunchSpec {
        command: WireVec::try_new(vec![
            WireText::try_new("sh").expect("short"),
            WireText::try_new("a\0b").expect("short"),
        ])
        .expect("two arguments"),
        ..LaunchSpec::default()
    };
    c.send(&ClientMsg::Launch {
        spec: nul,
        place: LaunchPlace::NewTab,
    });
    c.wait_until("second notice", |c| c.notices.len() == 2);
    assert_eq!(
        c.notices[1],
        "ignored an invalid message: command arg holds a character it cannot carry"
    );

    // The connection is kept, no tab was started, and the next message works.
    c.type_str(t, "echo $((300+33))\n");
    c.wait_screen(t, "333");
    assert!(!c.eof);
    assert_eq!(c.workspace.as_ref().map(|w| w.tabs.len()), Some(1));
}

#[test]
fn a_frame_over_the_client_cap_drops_the_client() {
    let server = TestServer::start();
    let (mut c, _) = attach(&server);
    let (mut other, t) = attach(&server);
    // A length one over the cap: refused from the length alone, before any body arrives.
    let len = u32::try_from(MAX_CLIENT_FRAME + 1).expect("fits");
    c.send_raw(&len.to_le_bytes()).expect("send");
    c.wait_eof();
    assert!(c.notices.is_empty(), "dropped without a notice");
    // Another client is unaffected.
    other.type_str(t, "echo $((40+2))\n");
    other.wait_screen(t, "42");
}

#[test]
fn a_claimed_count_over_the_frame_drops_the_client() {
    let server = TestServer::start();
    let (mut c, _) = attach(&server);
    // A `Launch` whose command claims `u32::MAX` arguments in a frame that holds none: postcard gives no length
    // hint for a claim over the bytes left, the list stops at the frame's end, and the frame is malformed.
    let launch = ClientMsg::Launch {
        spec: LaunchSpec::default(),
        place: LaunchPlace::NewTab,
    };
    let mut body = vec![index(&launch), 0x00];
    body.extend(varint(u64::from(u32::MAX)));
    c.send_raw(&frame(&body)).expect("send");
    c.wait_eof();
    assert!(
        c.notices.is_empty(),
        "a malformed frame drops the client, no notice"
    );
}

#[test]
fn an_over_cap_hello_is_dropped_without_a_notice() {
    let server = TestServer::start();
    // A handshake frame over the handshake cap: dropped from the length alone, at once, not when the handshake's
    // deadline (2 s) ends the wait for a body that never comes.
    let s = server.raw_stream();
    let len = u32::try_from(MAX_HANDSHAKE_FRAME + 1).expect("fits");
    let started = Instant::now();
    std::io::Write::write_all(&mut &s, &len.to_le_bytes()).expect("send");
    assert!(read_to_end(&s).is_empty(), "no Welcome, no notice");
    let took = started.elapsed();
    assert!(took < Duration::from_millis(1500), "dropped after {took:?}");

    // A `Hello` whose version is one byte over its cap: refused while it decodes, dropped.
    let s = server.raw_stream();
    let mut body = vec![index(&common::hello())];
    body.extend(varint(u64::from(PROTO_VERSION)));
    body.extend(text_bytes(&"v".repeat(MAX_VERSION + 1)));
    std::io::Write::write_all(&mut &s, &frame(&body)).expect("send");
    assert!(read_to_end(&s).is_empty(), "no Welcome, no notice");

    // An `Attach` whose session variable is one byte over its cap: welcomed, then dropped.
    let s = server.raw_stream();
    send_hello(&s);
    let attach_msg = ClientMsg::Attach {
        to: AttachTo::Default,
        launch: None,
        env: Box::default(),
    };
    // `to: Default`, `launch: None`, then the four variables: `display` over the cap, the rest `None`.
    let mut body = vec![index(&attach_msg), 0x00, 0x00, 0x01];
    body.extend(text_bytes(&"d".repeat(MAX_ARG + 1)));
    body.extend([0x00, 0x00, 0x00]);
    std::io::Write::write_all(&mut &s, &frame(&body)).expect("send");
    let got = read_to_end(&s);
    assert!(
        matches!(got.as_slice(), [ServerMsg::Welcome { .. }]),
        "Welcome, then the end: {got:?}"
    );
    // The server keeps running for a normal client.
    let (c, _) = attach(&server);
    assert!(c.workspace.is_some());
}

#[test]
fn trickling_hello_is_cut_at_the_total_deadline() {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};

    // The server's HANDSHAKE_TIMEOUT is 2 s. This covers the Hello half of
    // the handshake; `attach_dripped_past_the_deadline_is_dropped` covers the
    // Attach half of the same deadline.
    const BOUND: Duration = Duration::from_secs(3);
    let server = TestServer::start();
    let s = server.raw_stream();
    let mut frame = Vec::new();
    let hello = ClientMsg::Hello {
        proto: PROTO_VERSION,
        client_version: "trickle".into(),
    };
    write_msg(&mut frame, &hello).expect("frame");

    // One byte every 500 ms keeps every single read inside the per-read
    // timeout; only a total deadline ends the connection. Reading with a
    // timeout one second past the bound means a regression fails the
    // assertion below instead of hanging.
    set_read_timeout(&s, Some(BOUND)).expect("timeout");
    let done = AtomicBool::new(false);
    let started = Instant::now();
    let ended = std::thread::scope(|scope| {
        scope.spawn(|| {
            for b in &frame {
                if done.load(Ordering::Acquire) || (&s).write_all(&[*b]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
        let mut byte = [0u8; 1];
        // EOF or a reset is the server ending the connection; a timeout is not.
        let ended = match (&s).read(&mut byte) {
            Ok(0) => true,
            Ok(_) => false,
            Err(e) => !matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ),
        };
        done.store(true, Ordering::Release);
        ended
    });
    assert!(
        ended,
        "the server kept a trickling handshake open past {BOUND:?} (took {:?})",
        started.elapsed()
    );
}

#[test]
fn older_client_gets_incompatible() {
    let server = TestServer::start();
    let s = server.raw_stream();
    let hello = ClientMsg::Hello {
        proto: PROTO_VERSION - 1,
        client_version: "past".into(),
    };
    write_msg(&mut &s, &hello).expect("send");
    set_read_timeout(&s, Some(LIVENESS)).expect("timeout");
    let mut reader = FrameReader::new(&s);
    match reader.read_msg::<ServerMsg>().expect("read") {
        Some(ServerMsg::Incompatible { server_proto, .. }) => {
            assert_eq!(server_proto, PROTO_VERSION);
        }
        other => panic!("expected Incompatible, got {other:?}"),
    }
    assert!(
        reader.read_msg::<ServerMsg>().expect("eof").is_none(),
        "connection closed after Incompatible"
    );
    // Nothing was attached for it.
    let (c, _) = attach(&server);
    assert!(
        c.workspace.as_ref().is_some_and(|w| !w.name.is_empty()),
        "a workspace was attached"
    );
}

/// A refusal only half-closes the connection: the client reads `Incompatible`
/// and then the end of the stream, and its `Attach`, written after both, is
/// still taken (a server that closed at once fails that write with a broken
/// pipe, every time).
#[test]
fn a_refused_client_can_still_write_after_it_read_the_end() {
    // A handshake wait no test outlasts: the server is still reading when the
    // late `Attach` arrives, however loaded the machine.
    let server = TestServer::start_with_waits(
        |_| {},
        ExitWaits {
            handshake: Duration::from_secs(600),
            ..ExitWaits::default()
        },
    );
    let s = server.raw_stream();
    let hello = ClientMsg::Hello {
        proto: PROTO_VERSION - 1,
        client_version: "past".into(),
    };
    write_msg(&mut &s, &hello).expect("send Hello");
    set_read_timeout(&s, Some(LIVENESS)).expect("timeout");
    let mut reader = FrameReader::new(&s);
    match reader.read_msg::<ServerMsg>().expect("read the refusal") {
        Some(ServerMsg::Incompatible { server_proto, .. }) => {
            assert_eq!(server_proto, PROTO_VERSION);
        }
        other => panic!("expected Incompatible, got {other:?}"),
    }
    assert!(
        reader
            .read_msg::<ServerMsg>()
            .expect("read the end")
            .is_none(),
        "the end of the stream follows the refusal"
    );
    let attach = ClientMsg::Attach {
        to: AttachTo::Default,
        launch: None,
        env: Box::default(),
    };
    if let Err(e) = write_msg(&mut &s, &attach) {
        panic!(
            "the server closed instead of half-closing: writing Attach failed: {:?} {e}",
            e.kind()
        );
    }
}

/// A refused client that sent `Hello` and `Attach` back to back, as
/// `jetty-ui` and the tray do, always reads `Incompatible` and then the end of
/// the stream: the server neither closes before the client's `Attach` is
/// written (the write would fail with a broken pipe) nor with it unread (the
/// client's read would fail with a reset). Many rounds, as the race is narrow:
/// the broken pipe is pinned deterministically above, but the reset (the
/// `Attach` unread at the close) only shows when the rounds race.
#[test]
fn a_refused_client_that_sent_its_whole_handshake_reads_the_refusal() {
    const ROUNDS: usize = 300;
    let server = TestServer::start();
    let hello = ClientMsg::Hello {
        proto: PROTO_VERSION - 1,
        client_version: "past".into(),
    };
    let attach = ClientMsg::Attach {
        to: AttachTo::Default,
        launch: None,
        env: Box::default(),
    };
    for round in 0..ROUNDS {
        let s = server.raw_stream();
        write_msg(&mut &s, &hello).expect("send Hello");
        if let Err(e) = write_msg(&mut &s, &attach) {
            panic!("round {round}: writing Attach failed: {:?} {e}", e.kind());
        }
        set_read_timeout(&s, Some(LIVENESS)).expect("timeout");
        let mut reader = FrameReader::new(&s);
        match reader.read_msg::<ServerMsg>() {
            Ok(Some(ServerMsg::Incompatible { server_proto, .. })) => {
                assert_eq!(server_proto, PROTO_VERSION);
            }
            Ok(other) => panic!("round {round}: expected Incompatible, got {other:?}"),
            Err(e) => panic!(
                "round {round}: reading the refusal failed: {:?} {e}",
                e.kind()
            ),
        }
        match reader.read_msg::<ServerMsg>() {
            Ok(None) => {}
            Ok(Some(other)) => panic!("round {round}: expected the end, got {other:?}"),
            Err(e) => panic!("round {round}: expected the end, got {:?} {e}", e.kind()),
        }
    }
}

#[test]
fn newer_client_is_welcomed_at_the_servers_version() {
    let server = TestServer::start();
    let s = server.raw_stream();
    let hello = ClientMsg::Hello {
        proto: PROTO_VERSION + 5,
        client_version: "future".into(),
    };
    write_msg(&mut &s, &hello).expect("send");
    set_read_timeout(&s, Some(LIVENESS)).expect("timeout");
    let mut reader = FrameReader::new(&s);
    match reader.read_msg::<ServerMsg>().expect("read") {
        Some(ServerMsg::Welcome { proto, .. }) => assert_eq!(proto, PROTO_VERSION),
        other => panic!("expected Welcome, got {other:?}"),
    }
}

/// The order a client that speaks several versions uses (ADR-0029): nothing after
/// `Hello` until `Welcome` arrives.
#[test]
fn attach_after_welcome_is_accepted() {
    let server = TestServer::start();
    let s = server.raw_stream();
    send_hello(&s);
    set_read_timeout(&s, Some(LIVENESS)).expect("timeout");
    let mut reader = FrameReader::new(&s);
    match reader.read_msg::<ServerMsg>().expect("read") {
        Some(ServerMsg::Welcome { proto, .. }) => assert_eq!(proto, PROTO_VERSION),
        other => panic!("expected Welcome, got {other:?}"),
    }
    let attach = ClientMsg::Attach {
        to: AttachTo::Default,
        launch: None,
        env: Box::default(),
    };
    write_msg(&mut &s, &attach).expect("send Attach");
    match reader.read_msg::<ServerMsg>().expect("read") {
        Some(ServerMsg::Workspace(_)) => {}
        other => panic!("expected Workspace, got {other:?}"),
    }
}

#[test]
fn client_that_never_sends_attach_does_not_block_others() {
    let server = TestServer::start();
    // Says Hello, then nothing.
    let half = server.raw_stream();
    send_hello(&half);
    let started = Instant::now();
    let (_c, _t) = attach(&server);
    let took = started.elapsed();
    // Well before the half-open client's 2 s handshake timeout.
    assert!(took < Duration::from_millis(1500), "attach took {took:?}");

    // The half-open client is dropped after the handshake timeout.
    set_read_timeout(&half, Some(LIVENESS)).expect("timeout");
    let mut reader = FrameReader::new(&half);
    // Welcome first, then the end of the connection.
    assert!(matches!(
        reader.read_msg::<ServerMsg>().expect("welcome"),
        Some(ServerMsg::Welcome { .. })
    ));
    assert!(
        reader
            .read_msg::<ServerMsg>()
            .expect("closed, not timed out")
            .is_none()
    );
}

#[test]
fn attach_dripped_past_the_deadline_is_dropped() {
    let server = TestServer::start();
    let s = server.raw_stream();
    send_hello(&s);
    // Half of an Attach frame, the rest never arrives in time: the 2 s cover
    // the whole handshake, however slowly the peer sends.
    let started = Instant::now();
    let mut bytes = Vec::new();
    write_msg(
        &mut bytes,
        &ClientMsg::Attach {
            to: AttachTo::Default,
            launch: None,
            env: Box::default(),
        },
    )
    .expect("encode");
    // One byte every 600 ms, the last byte withheld: the drip runs to about
    // 3 s, well past the 2 s deadline. Only a deadline over the whole
    // handshake closes the socket mid-drip; a per-read timeout is reset by
    // every byte and would stay open until the drip stopped.
    let mut closed_at = None;
    for (i, b) in bytes[..bytes.len() - 1].iter().enumerate() {
        std::thread::sleep(Duration::from_millis(600));
        if std::io::Write::write_all(&mut &s, std::slice::from_ref(b)).is_err() {
            closed_at = Some(i);
            break;
        }
    }
    assert!(
        closed_at.is_some(),
        "the server kept a dripping client open past the handshake deadline ({:?})",
        started.elapsed()
    );
    assert!(started.elapsed() >= Duration::from_secs(2));
}

#[test]
fn first_message_after_hello_must_be_attach() {
    let server = TestServer::start();
    let s = server.raw_stream();
    send_hello(&s);
    write_msg(&mut &s, &ClientMsg::QuitAll).expect("send QuitAll");
    set_read_timeout(&s, Some(LIVENESS)).expect("timeout");
    let mut reader = FrameReader::new(&s);
    loop {
        match reader.read_msg::<ServerMsg>().expect("read") {
            Some(ServerMsg::Welcome { .. }) => {}
            Some(other) => panic!("no workspace expected, got {other:?}"),
            None => break,
        }
    }
    // The server keeps running for a normal client.
    let (c, _) = attach(&server);
    assert!(
        c.workspace.as_ref().is_some_and(|w| !w.name.is_empty()),
        "a workspace was attached"
    );
}

/// The range from the oldest line `u` holds to the end of its last row (120 columns).
fn whole_history(u: &jetty_protocol::TermUpdate) -> PosRange {
    let last = u.row_starts.last().expect("a row");
    PosRange::new(
        u.oldest,
        Pos::new(last.screen, last.line, last.offset + 119),
    )
}

#[test]
fn client_that_stops_reading_is_dropped_not_buffered() {
    const LINES: u32 = 10_000;
    // A small queue budget (64 messages), so a short flood of queries crosses
    // it; the production budget has its own unit test.
    let server = TestServer::start_with_config(|c| {
        c.scrollback = LINES as usize + 100;
        c.queue_budget.msgs = 64;
    });

    // A raw client: Hello and Attach, then read up to the first workspace view.
    let s = server.raw_stream();
    send_hello(&s);
    let attach_msg = ClientMsg::Attach {
        to: AttachTo::Default,
        launch: None,
        env: Box::default(),
    };
    write_msg(&mut &s, &attach_msg).expect("send Attach");
    set_read_timeout(&s, Some(LIVENESS)).expect("timeout");
    let mut reader = FrameReader::new(&s);
    let (stuck_workspace, term) = loop {
        match reader.read_msg::<ServerMsg>().expect("read") {
            Some(ServerMsg::Workspace(ws)) if !ws.tabs.is_empty() => {
                let term = leaves(&ws.tabs[0])[0];
                break (ws, term);
            }
            Some(_) => {}
            None => panic!("eof before workspace"),
        }
    };
    write_msg(&mut &s, &ClientMsg::Pace { refresh_hz: 60.0 }).expect("pace");

    // Fill the history with 10,000 lines of 100 characters (on a terminal
    // wide enough not to wrap them), acking updates until it is all there.
    write_msg(
        &mut &s,
        &ClientMsg::Resize {
            term: TerminalId::from(term),
            cols: 120,
            rows: 24,
        },
    )
    .expect("resize");
    let input = format!("yes {} | head -n {LINES}\n", "a".repeat(100));
    write_msg(
        &mut &s,
        &ClientMsg::Text {
            term: TerminalId::from(term),
            text: WireText::try_new(input).expect("within the input cap"),
        },
    )
    .expect("type");
    let whole = loop {
        match reader.read_msg::<ServerMsg>().expect("read") {
            Some(ServerMsg::TermUpdate(u)) => {
                write_msg(
                    &mut &s,
                    &ClientMsg::FrameDone {
                        seq: u.seq,
                        draw_ms: 1.0,
                    },
                )
                .expect("ack");
                if u.history >= LINES - 50 {
                    break whole_history(&u);
                }
            }
            Some(_) => {}
            None => panic!("eof while filling history"),
        }
    };

    // A second window, attached while the first still is.
    let (mut other, other_term) = attach(&server);

    // Ask for the whole history (about 1 MB each) over and over, and never
    // read. The session builds one answer at a time and blocks writing it, so
    // no answer is buffered; every query counts against the window's budget
    // until its answer is written, so the unanswered ones cross it.
    let select = ClientMsg::SelectRange {
        term: TerminalId::from(term),
        range: whole,
        block: false,
    };
    for _ in 0..1000 {
        if write_msg(&mut &s, &select).is_err() {
            break; // already dropped
        }
    }

    // Never read: only the server dropping this client can end the
    // connection, and then writes to it fail (it was shut down in both
    // directions). Poll with a harmless message until one does.
    // The probe runs on its own thread so that a write that blocks (the
    // regression: nothing is dropped) cannot hang the test: at the deadline
    // the test shuts the stream down itself, which fails the write, and
    // reports the failure.
    let pace = ClientMsg::Pace { refresh_hz: 60.0 };
    let deadline = Instant::now() + Duration::from_secs(30);
    let dropped = std::thread::scope(|scope| {
        let probe = scope.spawn(|| {
            while write_msg(&mut &s, &pace).is_ok() {
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        while !probe.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        let dropped = probe.is_finished();
        if !dropped {
            let _ = shutdown_stream(&s);
        }
        dropped
    });
    assert!(dropped, "the stuck client was not dropped");

    // Another client still works.
    other.type_str(other_term, "echo alive$((2*2))\n");
    other.wait_screen(other_term, "alive4");

    // The dropped client's workspace survived: a new window gets it back,
    // terminal included.
    let mut third = server.connect();
    let ws = third.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.name, stuck_workspace.name);
    assert!(active_terms(&ws).contains(&term), "the terminal survived");
}
