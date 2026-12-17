#![allow(clippy::expect_used)]

use witty_platform::{seq_connect_at, seq_listen_at};
use witty_protocol::TerminalId;

use super::*;

/// Bounds every wait, so a hang fails instead of stalling.
const LIVENESS: Duration = Duration::from_secs(10);

/// A connection's reader running on the keeper's end of a socket; the peer's end, and the reader's events.
fn reading() -> (SeqStream, Receiver<Event>, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("keeper.sock");
    let listener = seq_listen_at(&path).expect("listen");
    let peer = seq_connect_at(&path).expect("connect");
    let stream = listener.accept().expect("accept");
    let (events_tx, events) = unbounded();
    start_connection(1, stream, 42, events_tx).expect("threads");
    (peer, events, dir)
}

fn send(s: &SeqStream, msg: &ToKeeper) {
    send_with_fds(s, &encode(msg).expect("encode"), &[]).expect("send");
}

/// A server's connection goes on past a packet the keeper cannot read: a later `Close` still reaches the main
/// thread, and the connection is not reported gone.
#[test]
fn a_server_connection_skips_a_packet_it_cannot_read() {
    let (peer, events, _dir) = reading();
    send(
        &peer,
        &ToKeeper::Hello {
            proto: KEEPER_PROTO,
            role: Role::Server,
        },
    );
    let Ok(Event::Hello { verdict, .. }) = events.recv_timeout(LIVENESS) else {
        panic!("no hello");
    };
    verdict.send(true).expect("verdict");

    // Not one message; then a `Close` carrying a descriptor it should not.
    send_with_fds(&peer, &[0x7f, 0x01, 0x02], &[]).expect("send");
    let (r, _w) = std::io::pipe().expect("pipe");
    let close = encode(&ToKeeper::Close {
        terminal: TerminalId(3),
    })
    .expect("encode");
    send_with_fds(&peer, &close, &[r.as_fd()]).expect("send");
    send(
        &peer,
        &ToKeeper::Close {
            terminal: TerminalId(4),
        },
    );
    match events.recv_timeout(LIVENESS) {
        Ok(Event::Msg { msg, fds, .. }) => {
            assert_eq!(
                msg,
                ToKeeper::Close {
                    terminal: TerminalId(4)
                }
            );
            assert!(fds.is_empty());
        }
        other => panic!("expected the later close, got {other:?}"),
    }
}

/// A server may not start a server: its `StartServerEnv` closes the connection, and never reaches the main
/// thread (its descriptor is closed with it).
#[test]
fn a_server_connection_that_sends_a_start_is_closed() {
    let (peer, events, _dir) = reading();
    send(
        &peer,
        &ToKeeper::Hello {
            proto: KEEPER_PROTO,
            role: Role::Server,
        },
    );
    let Ok(Event::Hello { verdict, .. }) = events.recv_timeout(LIVENESS) else {
        panic!("no hello");
    };
    verdict.send(true).expect("verdict");

    let (r, _w) = std::io::pipe().expect("pipe");
    let start = encode(&ToKeeper::StartServerEnv {
        exe: b"/bin/true".to_vec(),
        args: vec![],
        log: b"/log".to_vec(),
    })
    .expect("encode");
    send_with_fds(&peer, &start, &[r.as_fd()]).expect("send");
    match events.recv_timeout(LIVENESS) {
        Ok(Event::Gone { conn }) => assert_eq!(conn, 1),
        other => panic!("expected the connection gone, got {other:?}"),
    }
}
