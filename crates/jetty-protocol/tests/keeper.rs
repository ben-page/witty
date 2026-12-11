//! The keeper protocol's wire: frozen handshake bytes, round trips, fd counts and the packet cap.
#![allow(clippy::expect_used)]

use jetty_protocol::TerminalId;
use jetty_protocol::keeper::{
    FromKeeper, HeldTerminal, KEEPER_MAX_FDS, KEEPER_MAX_PACKET, KEEPER_PROTO, KeeperError, Role,
    ToKeeper, decode, encode, negotiate,
};

fn all_to() -> Vec<ToKeeper> {
    vec![
        ToKeeper::Hello {
            proto: KEEPER_PROTO,
            role: Role::Starter,
        },
        ToKeeper::Hello {
            proto: KEEPER_PROTO,
            role: Role::Server,
        },
        ToKeeper::StartServer {
            exe: b"/usr/bin/jetty-server".to_vec(),
            args: vec![b"--serve".to_vec(), vec![0xff, 0x00, 0x80]],
            env: vec![
                (b"HOME".to_vec(), b"/home/u".to_vec()),
                (b"EMPTY".to_vec(), vec![]),
                (vec![0xfe, b'X'], vec![0xff, b'=', 0x00]),
            ],
            log: b"/tmp/log".to_vec(),
        },
        ToKeeper::Register {
            terminal: TerminalId::from(7),
            pid: 4242,
        },
        ToKeeper::Close {
            terminal: TerminalId::from(7),
        },
        ToKeeper::TakeOrphans,
        ToKeeper::List,
    ]
}

fn all_from() -> Vec<FromKeeper> {
    vec![
        FromKeeper::Welcome { proto: 1 },
        FromKeeper::Refused { keeper_proto: 2 },
        FromKeeper::Started { pid: 99 },
        FromKeeper::StartFailed {
            text: "no such file".into(),
        },
        FromKeeper::ServerExited { code: None },
        FromKeeper::ServerExited { code: Some(-1) },
        FromKeeper::Exited {
            terminal: TerminalId::from(3),
            code: Some(0),
        },
        FromKeeper::Orphan {
            terminal: TerminalId::from(3),
            pid: 17,
        },
        FromKeeper::OrphansDone,
        FromKeeper::Held {
            terminals: vec![
                HeldTerminal {
                    terminal: TerminalId::from(1),
                    server: 10,
                    pid: 11,
                },
                HeldTerminal {
                    terminal: TerminalId::from(2),
                    server: 10,
                    pid: 12,
                },
            ],
        },
    ]
}

/// Literal bytes, written by hand and never regenerated: postcard writes the variant index, then the fields
/// (a varint `proto`, the `Role` index).
#[test]
fn hello_and_welcome_are_frozen() {
    let starter = ToKeeper::Hello {
        proto: 1,
        role: Role::Starter,
    };
    let server = ToKeeper::Hello {
        proto: 1,
        role: Role::Server,
    };
    let welcome = FromKeeper::Welcome { proto: 1 };
    assert_eq!(encode(&starter).expect("encode"), [0x00, 0x01, 0x00]);
    assert_eq!(encode(&server).expect("encode"), [0x00, 0x01, 0x01]);
    assert_eq!(encode(&welcome).expect("encode"), [0x00, 0x01]);
    assert_eq!(
        decode::<ToKeeper>(&[0x00, 0x01, 0x00]).expect("decode"),
        starter
    );
    assert_eq!(
        decode::<ToKeeper>(&[0x00, 0x01, 0x01]).expect("decode"),
        server
    );
    assert_eq!(
        decode::<FromKeeper>(&[0x00, 0x01]).expect("decode"),
        welcome
    );
}

#[test]
fn every_message_round_trips() {
    for msg in all_to() {
        let bytes = encode(&msg).expect("encode");
        assert_eq!(decode::<ToKeeper>(&bytes).expect("decode"), msg);
    }
    for msg in all_from() {
        let bytes = encode(&msg).expect("encode");
        assert_eq!(decode::<FromKeeper>(&bytes).expect("decode"), msg);
    }
}

#[test]
fn fd_counts_are_pinned() {
    for msg in all_to() {
        let want = if matches!(msg, ToKeeper::Register { .. }) {
            2
        } else {
            0
        };
        assert_eq!(msg.fd_count(), want, "{msg:?}");
    }
    for msg in all_from() {
        let want = if matches!(msg, FromKeeper::Orphan { .. }) {
            2
        } else {
            0
        };
        assert_eq!(msg.fd_count(), want, "{msg:?}");
    }
}

/// Every reader takes up to `KEEPER_MAX_FDS` descriptors with a packet, so no message may carry more.
#[test]
fn no_message_carries_more_than_keeper_max_fds() {
    assert_eq!(KEEPER_MAX_FDS, 2);
    for msg in all_to() {
        assert!(msg.fd_count() <= KEEPER_MAX_FDS, "{msg:?}");
    }
    for msg in all_from() {
        assert!(msg.fd_count() <= KEEPER_MAX_FDS, "{msg:?}");
    }
}

/// The version each message first appeared in: a sender sends it only to a peer that speaks that version or a
/// later one. Every message is in version 1; a message appended later names its own version here.
#[test]
fn every_message_is_in_version_1() {
    for msg in all_to() {
        assert_eq!(msg.since(), 1, "{msg:?}");
    }
    for msg in all_from() {
        assert_eq!(msg.since(), 1, "{msg:?}");
    }
}

/// A message's name, for logs: the variant alone, never its fields (`StartServer` carries the starter's whole
/// environment, API keys included).
#[test]
fn a_message_name_is_its_variant_alone() {
    let to: Vec<&str> = all_to().iter().map(ToKeeper::name).collect();
    assert_eq!(
        to,
        [
            "Hello",
            "Hello",
            "StartServer",
            "Register",
            "Close",
            "TakeOrphans",
            "List"
        ]
    );
    let from: Vec<&str> = all_from().iter().map(FromKeeper::name).collect();
    assert_eq!(
        from,
        [
            "Welcome",
            "Refused",
            "Started",
            "StartFailed",
            "ServerExited",
            "ServerExited",
            "Exited",
            "Orphan",
            "OrphansDone",
            "Held"
        ]
    );
}

/// Both ends speak the lower of their versions; a peer that says version 0 speaks none.
#[test]
fn a_connection_speaks_the_lower_version() {
    assert_eq!(negotiate(0), None);
    assert_eq!(negotiate(1), Some(1));
    assert_eq!(negotiate(KEEPER_PROTO + 1), Some(KEEPER_PROTO));
    assert_eq!(negotiate(u32::MAX), Some(KEEPER_PROTO));
}

#[test]
fn an_oversized_packet_is_refused() {
    let big = vec![0u8; KEEPER_MAX_PACKET + 1];
    assert!(matches!(
        decode::<ToKeeper>(&big),
        Err(KeeperError::TooLarge { .. })
    ));
    let msg = ToKeeper::StartServer {
        exe: vec![b'x'; KEEPER_MAX_PACKET],
        args: vec![],
        env: vec![],
        log: vec![],
    };
    assert!(matches!(encode(&msg), Err(KeeperError::TooLarge { .. })));
    // An environment counts toward the cap too.
    let msg = ToKeeper::StartServer {
        exe: b"/usr/bin/jetty-server".to_vec(),
        args: vec![],
        env: vec![(b"BIG".to_vec(), vec![b'x'; KEEPER_MAX_PACKET])],
        log: vec![],
    };
    assert!(matches!(encode(&msg), Err(KeeperError::TooLarge { .. })));
}

#[test]
fn a_malformed_packet_is_refused() {
    assert!(matches!(
        decode::<ToKeeper>(&[0x7f]),
        Err(KeeperError::Malformed(_))
    ));
    // Trailing bytes after a whole message.
    assert!(matches!(
        decode::<ToKeeper>(&[0x00, 0x01, 0x00, 0x00]),
        Err(KeeperError::Malformed(_))
    ));
}
