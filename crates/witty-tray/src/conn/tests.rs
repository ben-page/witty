#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use std::io::Write;
use std::path::{Path, PathBuf};

use crossbeam_channel::RecvTimeoutError;
use witty_platform::{
    accept, connect_at, listen_at, runtime_dir_in, set_read_timeout, socket_path_in,
};
use witty_protocol::{PROTO_VERSION, write_msg};

/// Every wait: long enough never to fire on a loaded machine.
const WAIT: Duration = Duration::from_secs(10);

/// A socket path in a fresh private runtime directory.
fn socket(dir: &tempfile::TempDir) -> PathBuf {
    // `tempdir` creates 0755; the runtime base must have no group or other bits.
    std::fs::set_permissions(
        dir.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    socket_path_in(&runtime_dir_in(dir.path()).unwrap())
}

/// A fake server that reads the client's `Hello`, answers with `reply` (or hangs up for `None`), and reads the
/// `Attach` that follows an accepted `Welcome`. It returns the `Hello`.
fn fake_server(sock: &Path, reply: Option<ServerMsg>) -> thread::JoinHandle<ClientMsg> {
    fake_server_then(sock, reply, |_| {})
}

/// As [`fake_server`], then `then` runs on the socket (it may send more), and the socket closes.
///
/// A client sends `Attach` only after it accepted the `Welcome`, so a refusal ends with none (the client closes).
fn fake_server_then(
    sock: &Path,
    reply: Option<ServerMsg>,
    then: impl FnOnce(&Stream) + Send + 'static,
) -> thread::JoinHandle<ClientMsg> {
    let listener = listen_at(sock).unwrap();
    thread::spawn(move || {
        let s = accept(&listener).unwrap();
        // A client that stays open fails the test within the timeout, instead of hanging it.
        set_read_timeout(&s, Some(WAIT)).unwrap();
        let mut r = FrameReader::new(&s);
        let hello = r.read_msg::<ClientMsg>().unwrap().unwrap();
        if let Some(m) = reply {
            write_msg(&mut &s, &m).unwrap();
            // Whatever follows the reply: an `Attach` after an accepted `Welcome`, or the client closing.
            let followed = r
                .read_msg::<ClientMsg>()
                .expect("the client neither wrote nor closed in time");
            if let Some(attach) = followed {
                assert!(
                    matches!(
                        attach,
                        ClientMsg::Attach {
                            to: AttachTo::Tray { launch_token: None },
                            launch: None,
                            ref env
                        } if **env == ClientEnv::default()
                    ),
                    "{attach:?}"
                );
            }
        }
        then(&s);
        hello
    })
}

#[test]
fn connect_tray_reports_incompatible() {
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(&dir);
    let server = fake_server(
        &sock,
        Some(ServerMsg::Incompatible {
            server_proto: PROTO_VERSION + 1,
            server_version: "99.0".into(),
        }),
    );
    let err = connect_tray(connect_at(&sock).unwrap(), None).unwrap_err();
    assert!(
        matches!(&err, TrayError::Incompatible { server_proto, server_version }
            if *server_proto == PROTO_VERSION + 1 && server_version == "99.0"),
        "{err:?}"
    );
    assert!(
        matches!(server.join().unwrap(), ClientMsg::Hello { proto, .. } if proto == PROTO_VERSION)
    );

    // A Welcome for another version is incompatible too.
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(&dir);
    let server = fake_server(
        &sock,
        Some(ServerMsg::Welcome {
            proto: PROTO_VERSION - 1,
            server_version: "0.0".into(),
        }),
    );
    let err = connect_tray(connect_at(&sock).unwrap(), None).unwrap_err();
    assert!(
        matches!(&err, TrayError::Incompatible { server_proto, .. } if *server_proto == PROTO_VERSION - 1),
        "{err:?}"
    );
    server.join().unwrap();

    // A server that hangs up during the handshake.
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(&dir);
    let server = fake_server(&sock, None);
    let err = connect_tray(connect_at(&sock).unwrap(), None).unwrap_err();
    assert!(matches!(err, TrayError::Handshake(_)), "{err:?}");
    server.join().unwrap();
}

/// A server that refused and closed before the tray wrote its handshake (one that does not wait for it): the
/// tray's write fails, and it still reports the refusal queued for it, not a hang-up.
#[test]
fn a_refusal_is_reported_when_the_server_closed_before_the_handshake_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(&dir);
    let listener = listen_at(&sock).unwrap();
    let client = connect_at(&sock).unwrap();
    let server = accept(&listener).unwrap();
    write_msg(
        &mut &server,
        &ServerMsg::Incompatible {
            server_proto: PROTO_VERSION + 1,
            server_version: "99.0".into(),
        },
    )
    .unwrap();
    drop(server);
    let err = connect_tray(client, None).unwrap_err();
    assert!(
        matches!(&err, TrayError::Incompatible { server_proto, server_version }
            if *server_proto == PROTO_VERSION + 1 && server_version == "99.0"),
        "{err:?}"
    );

    // With no reply queued, the failed write is a hang-up.
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(&dir);
    let listener = listen_at(&sock).unwrap();
    let client = connect_at(&sock).unwrap();
    drop(accept(&listener).unwrap());
    let err = connect_tray(client, None).unwrap_err();
    assert!(
        matches!(err, TrayError::Handshake(m) if m == HUNG_UP),
        "{err:?}"
    );
}

fn welcome() -> ServerMsg {
    ServerMsg::Welcome {
        proto: PROTO_VERSION,
        server_version: "0.0".into(),
    }
}

/// Connects to a server that sends a Welcome and then `then`; returns how the reader said it ended, after
/// `incoming` closed, and the messages that came through.
fn read_end_after(
    then: impl FnOnce(&Stream) + Send + 'static,
) -> (Option<ReadEnd>, Vec<ServerMsg>) {
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(&dir);
    let server = fake_server_then(&sock, Some(welcome()), then);
    let conn = connect_tray(connect_at(&sock).unwrap(), None).unwrap();
    let mut got = Vec::new();
    loop {
        match conn.incoming.recv_timeout(WAIT) {
            Ok(m) => got.push(m),
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => panic!("the connection did not end"),
        }
    }
    let end = conn.read_end.try_recv().ok();
    // Closing our side frees a server still writing a frame the reader refused to read.
    drop(conn);
    server.join().unwrap();
    (end, got)
}

/// A frame whose length prefix is `claimed` and whose body is `body` (which may be shorter).
fn raw_frame(claimed: u32, body: &[u8]) -> Vec<u8> {
    let mut f = claimed.to_le_bytes().to_vec();
    f.extend_from_slice(body);
    f
}

#[test]
fn a_refused_server_message_is_told_apart_from_a_hang_up() {
    // A clean end of stream.
    let (end, got) = read_end_after(|_| {});
    assert_eq!((end, got.len()), (Some(ReadEnd::Closed), 0));
    // A valid message, then the end: the message still arrives first.
    let (end, got) = read_end_after(|s| write_msg(&mut &*s, &ServerMsg::WindowClosed).unwrap());
    assert_eq!(end, Some(ReadEnd::Closed));
    assert!(
        matches!(got.as_slice(), [ServerMsg::WindowClosed]),
        "{got:?}"
    );
    // A socket that dies in the middle of a frame.
    let (end, _) = read_end_after(|s| {
        (&*s).write_all(&raw_frame(10, &[1, 2, 3])).unwrap();
    });
    assert_eq!(
        end,
        Some(ReadEnd::Closed),
        "a broken connection is not a refusal"
    );
    // Bytes that do not decode.
    let (end, got) = read_end_after(|s| {
        (&*s).write_all(&raw_frame(3, &[0xff, 0xff, 0xff])).unwrap();
    });
    assert_eq!(end, Some(ReadEnd::Refused));
    assert!(got.is_empty(), "{got:?}");
    // A message that fails validation (a screen update with no rows).
    let (end, got) = read_end_after(|s| {
        let update = witty_protocol::TermUpdate::default();
        write_msg(&mut &*s, &ServerMsg::TermUpdate(update)).unwrap();
    });
    assert_eq!(end, Some(ReadEnd::Refused));
    assert!(got.is_empty(), "the refused message is not queued: {got:?}");
    // A message with a field past its cap, refused while it decodes (a notice longer than the wire carries: its
    // variant index, then its text).
    let (end, got) = read_end_after(|s| {
        let mut empty = Vec::new();
        write_msg(&mut empty, &ServerMsg::notice("")).unwrap();
        let len = witty_protocol::MAX_NOTICE + 1;
        // The index, then the text's length as a little-endian base-128 varint, then the text.
        let mut body = vec![empty[4]];
        let mut n = len;
        while n >= 0x80 {
            body.push(u8::try_from(n & 0x7f).unwrap() | 0x80);
            n >>= 7;
        }
        body.push(u8::try_from(n).unwrap());
        body.extend(std::iter::repeat_n(b'x', len));
        let claimed = u32::try_from(body.len()).unwrap();
        (&*s).write_all(&raw_frame(claimed, &body)).unwrap();
    });
    assert_eq!(end, Some(ReadEnd::Refused));
    assert!(got.is_empty(), "the refused message is not queued: {got:?}");
}

#[test]
fn connect_tray_sends_hello_then_attach() {
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(&dir);
    let listener = listen_at(&sock).unwrap();
    let server = thread::spawn(move || {
        let s = accept(&listener).unwrap();
        let mut r = FrameReader::new(&s);
        let hello = r.read_msg::<ClientMsg>().unwrap().unwrap();
        write_msg(&mut &s, &welcome()).unwrap();
        let attach = r.read_msg::<ClientMsg>().unwrap().unwrap();
        (hello, attach)
    });
    let _conn = connect_tray(connect_at(&sock).unwrap(), None).unwrap();
    let (hello, attach) = server.join().unwrap();
    assert!(matches!(hello, ClientMsg::Hello { proto, .. } if proto == PROTO_VERSION));
    assert!(
        matches!(
            attach,
            ClientMsg::Attach {
                to: AttachTo::Tray { launch_token: None },
                launch: None,
                ref env
            } if **env == ClientEnv::default()
        ),
        "{attach:?}"
    );
}

#[test]
fn connect_tray_attaches_with_the_launch_token_it_is_given() {
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(&dir);
    let listener = listen_at(&sock).unwrap();
    let server = thread::spawn(move || {
        let s = accept(&listener).unwrap();
        let mut r = FrameReader::new(&s);
        r.read_msg::<ClientMsg>().unwrap().unwrap();
        write_msg(&mut &s, &welcome()).unwrap();
        r.read_msg::<ClientMsg>().unwrap().unwrap()
    });
    let token = witty_protocol::WireToken::try_new("0123456789abcdef0123456789abcdef").unwrap();
    let _conn = connect_tray(connect_at(&sock).unwrap(), Some(token.clone())).unwrap();
    let attach = server.join().unwrap();
    assert!(
        matches!(
            &attach,
            ClientMsg::Attach { to: AttachTo::Tray { launch_token: Some(t) }, .. } if *t == token
        ),
        "{attach:?}"
    );
}

#[test]
fn a_frame_over_the_handshake_cap_arrives_once_welcomed() {
    let text = "a".repeat(MAX_HANDSHAKE_FRAME + 1024);
    let sent = text.clone();
    let (end, got) = read_end_after(move |s| {
        let msg = ServerMsg::SelectedText {
            text: witty_protocol::WireText::cut(sent),
        };
        write_msg(&mut &*s, &msg).unwrap();
    });
    assert_eq!(end, Some(ReadEnd::Closed));
    assert!(
        matches!(got.as_slice(), [ServerMsg::SelectedText { text: t }] if t.as_str() == text),
        "{} messages",
        got.len()
    );
}
