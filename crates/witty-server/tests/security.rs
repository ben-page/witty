//! Hostile or broken peers: silent and stuck clients, oversized values,
//! protocol mismatch. On scripted terminals. A test that a peer is not held
//! up by another sets the handshake wait past [`LIVENESS`], so only a
//! handshake that runs on its own lets it through in time. A test of the
//! limit itself runs under production's ([`limited_handshakes`]), read from
//! `witty_server`, never copied: the other tests' servers have a longer one.

#![allow(clippy::expect_used)]

mod common;

use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{
    ClientOptions, LIVENESS, TestServer, active_terms, attach, leaves, script, send_hello,
    type_reaches,
};
use witty_platform::{Stream, set_read_timeout, shutdown_stream};
use witty_protocol::{
    AttachTo, ClientEnv, ClientMsg, FrameReader, LaunchPlace, LaunchSpec, MAX_ARG,
    MAX_CLIENT_FRAME, MAX_HANDSHAKE_FRAME, MAX_INPUT, MAX_VERSION, PROTO_VERSION, Pos, PosRange,
    ServerMsg, TerminalId, WireText, WireVec, write_msg,
};
use witty_pty::testing::ScriptedSpawner;
use witty_server::HANDSHAKE_TIMEOUT;

/// A handshake wait no test outlasts.
const HELD: Duration = Duration::from_secs(600);

/// A server with production's handshake limit ([`HANDSHAKE_TIMEOUT`]).
fn limited_handshakes() -> (TestServer, Arc<ScriptedSpawner>) {
    TestServer::scripted_with(|cfg| cfg.exit_waits.handshake = HANDSHAKE_TIMEOUT)
}

/// A server whose handshakes wait [`HELD`]: a peer that is let through in
/// time was not held up by a handshake that has not ended.
fn held_handshakes() -> (TestServer, Arc<ScriptedSpawner>) {
    TestServer::scripted_with(|cfg| cfg.exit_waits.handshake = HELD)
}

#[test]
fn silent_client_does_not_block_others() {
    let (server, spawner) = held_handshakes();

    // Connected but never says Hello: its handshake waits `HELD`, so this
    // attach completes only if handshakes run off the accept loop.
    let _silent = server.raw_stream();
    let (mut c, t) = attach(&server);

    // Attached but never reads, after its terminal wrote a burst far over its
    // queue budget.
    let stuck = server.connect_with(ClientOptions {
        read: false,
        ..ClientOptions::default()
    });
    let stuck_ws = stuck.workspace.clone().expect("stuck workspace");
    script(&spawner, leaves(&stuck_ws.tabs[0])[0]).output(&b"y\r\n".repeat(256 * 1024));

    type_reaches(&mut c, &spawner, t, "echo alive$((2*2))\n");
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_workspace(|w| w.tabs.len() == 2);

    // A silent client is dropped once the handshake's limit ends.
    let (server, _spawner) = limited_handshakes();
    let silent = server.raw_stream();
    set_read_timeout(&silent, Some(LIVENESS)).expect("timeout");
    let mut buf = [0u8; 1];
    let n = (&silent).read(&mut buf).expect("closed, not timed out");
    assert_eq!(n, 0);
}

#[test]
fn oversized_resize_rejected_not_applied() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    c.wait_until("first update", |c| c.size_of(t).is_some());
    assert_eq!(c.size_of(t), Some((80, 24)));

    c.send(&ClientMsg::Resize {
        term: TerminalId::from(t),
        cols: 5000,
        rows: 24,
        cell_px: None,
    });
    c.wait_until("notice", |c| !c.notices.is_empty());
    // The connection is kept and the size unchanged.
    type_reaches(&mut c, &spawner, t, "echo $((300+33))\n");
    assert_eq!(c.size_of(t), Some((80, 24)));

    c.send(&ClientMsg::Resize {
        term: TerminalId::from(t),
        cols: 100,
        rows: 30,
        cell_px: None,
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
    let (server, spawner) = TestServer::scripted();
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
    type_reaches(&mut c, &spawner, t, "echo $((300+33))\n");
    assert!(!c.eof);
    assert_eq!(c.workspace.as_ref().map(|w| w.tabs.len()), Some(1));
}

#[test]
fn a_frame_over_the_client_cap_drops_the_client() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, _) = attach(&server);
    let (mut other, t) = attach(&server);
    // A length one over the cap: refused from the length alone, before any body arrives.
    let len = u32::try_from(MAX_CLIENT_FRAME + 1).expect("fits");
    c.send_raw(&len.to_le_bytes()).expect("send");
    c.wait_eof();
    assert!(c.notices.is_empty(), "dropped without a notice");
    // Another client is unaffected.
    type_reaches(&mut other, &spawner, t, "echo $((40+2))\n");
}

#[test]
fn a_claimed_count_over_the_frame_drops_the_client() {
    let (server, _spawner) = TestServer::scripted();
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
    let (server, _spawner) = held_handshakes();
    // A handshake frame over the handshake cap: dropped from the length alone, at once, not when the handshake's
    // deadline (here `HELD`, past `read_to_end`'s `LIVENESS`) ends the wait for a body that never comes.
    let s = server.raw_stream();
    let len = u32::try_from(MAX_HANDSHAKE_FRAME + 1).expect("fits");
    std::io::Write::write_all(&mut &s, &len.to_le_bytes()).expect("send");
    assert!(read_to_end(&s).is_empty(), "no Welcome, no notice");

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

    // This covers the Hello half of the handshake's limit;
    // `attach_dripped_past_the_deadline_is_dropped` covers the Attach half.
    let limit = HANDSHAKE_TIMEOUT;
    let (server, _spawner) = limited_handshakes();
    let s = server.raw_stream();
    let mut frame = Vec::new();
    let hello = ClientMsg::Hello {
        proto: PROTO_VERSION,
        client_version: "trickle".into(),
    };
    write_msg(&mut frame, &hello).expect("frame");
    // The scenario: a peer that trickles one byte per step keeps every read
    // short, and its whole Hello takes longer than the limit. Only a limit
    // on the whole handshake ends the connection before the Hello is in; a
    // server without one would answer it with `Welcome`. The whole Hello
    // takes about 1.5 limits.
    let steps = u32::try_from(frame.len()).expect("a short frame");
    let step = limit * 3 / (2 * steps);
    assert!(step * steps > limit, "the trickle must outlast the limit");

    set_read_timeout(&s, Some(LIVENESS)).expect("timeout");
    let done = AtomicBool::new(false);
    let started = Instant::now();
    let ended = std::thread::scope(|scope| {
        scope.spawn(|| {
            for b in &frame {
                if done.load(Ordering::Acquire) || (&s).write_all(&[*b]).is_err() {
                    break;
                }
                // The scenario's pace, not a wait for the server.
                std::thread::sleep(step);
            }
        });
        let mut byte = [0u8; 1];
        // EOF or a reset is the server ending the connection; a byte (its
        // `Welcome`) or a timeout is not.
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
        "the server kept a trickling handshake open (it ended after {:?})",
        started.elapsed()
    );
}

#[test]
fn older_client_gets_incompatible() {
    let (server, _spawner) = TestServer::scripted();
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
    let (server, _spawner) = held_handshakes();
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
/// `witty-ui` and the tray do, always reads `Incompatible` and then the end of
/// the stream: the server neither closes before the client's `Attach` is
/// written (the write would fail with a broken pipe) nor with it unread (the
/// client's read would fail with a reset). Many rounds, as the race is narrow:
/// the broken pipe is pinned deterministically above, but the reset (the
/// `Attach` unread at the close) only shows when the rounds race.
#[test]
fn a_refused_client_that_sent_its_whole_handshake_reads_the_refusal() {
    const ROUNDS: usize = 300;
    let (server, _spawner) = TestServer::scripted();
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
    let (server, _spawner) = TestServer::scripted();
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
    let (server, _spawner) = TestServer::scripted();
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

/// The handshake can read the first command before it hands the reader
/// to the client's thread. Send Attach and that command in a single write.
#[test]
fn a_sync_pipelined_with_attach_reaches_the_router() {
    let (server, _spawner) = TestServer::scripted();
    let s = server.raw_stream();
    set_read_timeout(&s, Some(LIVENESS)).expect("timeout");
    send_hello(&s);
    let mut reader = FrameReader::new(&s);
    assert!(matches!(
        reader.read_msg::<ServerMsg>().expect("welcome"),
        Some(ServerMsg::Welcome { .. })
    ));
    let mut frames = Vec::new();
    let attach = ClientMsg::Attach {
        to: AttachTo::Default,
        launch: None,
        env: Box::default(),
    };
    write_msg(&mut frames, &attach).expect("encode Attach");
    write_msg(&mut frames, &ClientMsg::Sync { id: 17 }).expect("encode Sync");
    std::io::Write::write_all(&mut &s, &frames).expect("send both");
    let deadline = Instant::now() + LIVENESS;
    loop {
        assert!(Instant::now() < deadline, "no Sync reply");
        if let ServerMsg::Synced { id } = reader.read_msg().expect("read").expect("open") {
            assert_eq!(id, 17);
            break;
        }
    }
}

#[test]
fn client_that_never_sends_attach_does_not_block_others() {
    let (server, _spawner) = held_handshakes();
    // Says Hello, then nothing: its handshake waits `HELD`, so this attach
    // completes only if it is not held up by it.
    let half = server.raw_stream();
    send_hello(&half);
    let (_c, _t) = attach(&server);

    // A half-open client is dropped once the handshake's limit ends.
    let (server, _spawner) = limited_handshakes();
    let half = server.raw_stream();
    send_hello(&half);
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
    let limit = HANDSHAKE_TIMEOUT;
    let (server, _spawner) = limited_handshakes();
    let s = server.raw_stream();
    send_hello(&s);
    // The Attach is padded past 100 bytes so the drip below never runs out
    // of bytes first; the rest of the frame never arrives in time, and the
    // limit covers the whole handshake, however slowly the peer sends.
    let started = Instant::now();
    let mut bytes = Vec::new();
    write_msg(
        &mut bytes,
        &ClientMsg::Attach {
            to: AttachTo::Default,
            launch: None,
            env: Box::new(ClientEnv {
                display: Some(WireText::cut("x".repeat(200))),
                ..ClientEnv::default()
            }),
        },
    )
    .expect("encode");
    assert!(
        bytes.len() > 100,
        "the padded Attach is {} bytes",
        bytes.len()
    );
    // The scenario: one byte per step, the last byte withheld, until the
    // write fails or five limits have passed. Only a limit over the whole
    // handshake closes the socket mid-drip; a per-read timeout is reset by
    // every byte and would stay open until the drip stopped. A healthy run
    // ends about one limit in, four limits inside the cap.
    let step = limit / 20;
    let cap = limit * 5;
    let mut closed_at = None;
    for b in &bytes[..bytes.len() - 1] {
        if started.elapsed() >= cap {
            break;
        }
        // The scenario's pace, not a wait for the server.
        std::thread::sleep(step);
        if std::io::Write::write_all(&mut &s, std::slice::from_ref(b)).is_err() {
            closed_at = Some(started.elapsed());
            break;
        }
    }
    let closed_at = closed_at.unwrap_or_else(|| {
        panic!(
            "the server kept a dripping client open past the handshake deadline ({:?})",
            started.elapsed()
        )
    });
    assert!(
        closed_at >= limit,
        "closed before the limit, at {closed_at:?}"
    );
    eprintln!("drip closed at {closed_at:?} of limit {limit:?}");
}

#[test]
fn first_message_after_hello_must_be_attach() {
    let (server, _spawner) = TestServer::scripted();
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

/// The range from the oldest line `u` holds to the end of its last row (120 columns). `u` carries row starts.
fn whole_history(u: &witty_protocol::TermUpdate) -> PosRange {
    let last = u.row_starts.as_ref().and_then(|s| s.last()).expect("a row");
    PosRange::new(
        u.oldest,
        Pos::new(last.screen, last.line, last.offset + 119),
    )
}

/// Reads `s`, acknowledging every update, until one satisfies `pred`, and
/// returns it.
fn ack_until(
    s: &Stream,
    reader: &mut FrameReader<&Stream>,
    what: &str,
    pred: impl Fn(&witty_protocol::TermUpdate) -> bool,
) -> witty_protocol::TermUpdate {
    loop {
        match reader.read_msg::<ServerMsg>().expect("read") {
            Some(ServerMsg::TermUpdate(u)) => {
                write_msg(
                    &mut &*s,
                    &ClientMsg::FrameDone {
                        seq: u.seq,
                        draw_ms: 1.0,
                    },
                )
                .expect("ack");
                if pred(&u) {
                    return u;
                }
            }
            Some(_) => {}
            None => panic!("eof while waiting for {what}"),
        }
    }
}

#[test]
fn client_that_stops_reading_is_dropped_not_buffered() {
    const LINES: u32 = 10_000;
    // A small queue budget (64 messages), so a short flood of queries crosses
    // it; the production budget has its own unit test.
    let (server, spawner) = TestServer::scripted_with(|c| {
        c.settings.emulator.scrollback = LINES as usize + 100;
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
            cell_px: None,
        },
    )
    .expect("resize");
    // The output follows the resize, as the shell's did: wait until an
    // update shows the new width.
    ack_until(&s, &mut reader, "the resize", |u| u.cols == 120);
    let line = format!("{}\r\n", "a".repeat(100));
    script(&spawner, term).output(line.repeat(LINES as usize).as_bytes());
    let full = ack_until(&s, &mut reader, "the filled history", |u| {
        u.history >= LINES - 50 && u.row_starts.is_some()
    });
    let whole = whole_history(&full);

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
    type_reaches(&mut other, &spawner, other_term, "echo alive$((2*2))\n");

    // The dropped client's workspace survived: a new window gets it back,
    // terminal included.
    let mut third = server.connect();
    let ws = third.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws.name, stuck_workspace.name);
    assert!(active_terms(&ws).contains(&term), "the terminal survived");
}
