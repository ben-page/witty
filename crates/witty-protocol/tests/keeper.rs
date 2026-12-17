//! The keeper protocol's wire: frozen handshake bytes, round trips, fd counts and the packet cap.
#![allow(clippy::expect_used)]

use witty_protocol::TerminalId;
use witty_protocol::keeper::{
    FromKeeper, HELD_PER_PACKET, HeldTerminal, KEEPER_MAX_ENV, KEEPER_MAX_FDS, KEEPER_MAX_PACKET,
    KEEPER_PROTO, KeeperError, Role, ToKeeper, decode, decode_env, encode, encode_env, negotiate,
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
            exe: b"/usr/bin/witty-server".to_vec(),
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
        ToKeeper::ServerInfo {
            takeover_proto: 1,
            build: "0.3.0 (abc1234)".into(),
        },
        ToKeeper::TakeOver {
            client: vec![b'/', 0xff, b'c'],
        },
        ToKeeper::TakeTerminals { from: 4321 },
        ToKeeper::ListServers,
        ToKeeper::End {
            server: 4321,
            terminal: TerminalId::from(9),
        },
        ToKeeper::TakeOverResult {
            ok: false,
            text: "the new server could not start".into(),
        },
        ToKeeper::StartServerEnv {
            exe: b"/usr/bin/witty-server".to_vec(),
            args: vec![b"--serve".to_vec(), vec![0xff, 0x00, 0x80]],
            log: b"/tmp/log".to_vec(),
        },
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
        FromKeeper::HandoffRequested {
            client: b"/usr/bin/witty".to_vec(),
        },
        FromKeeper::HandoffChannel { old: 4321 },
        FromKeeper::Server {
            pid: 4321,
            takeover_proto: 1,
            build: "0.3.0 (abc1234)".into(),
        },
        FromKeeper::ServersDone,
        FromKeeper::TakeOverDone {
            ok: true,
            text: "done".into(),
        },
        FromKeeper::Busy,
        FromKeeper::Ended {
            terminal: TerminalId::from(4),
            code: Some(3),
        },
        FromKeeper::Ended {
            terminal: TerminalId::from(5),
            code: None,
        },
        FromKeeper::HeldMore {
            terminals: vec![HeldTerminal {
                terminal: TerminalId::from(1),
                server: 10,
                pid: 11,
            }],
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

/// Version 2 appended messages and bumped the version, and left the first bytes of the old ones alone: `Hello`
/// still encodes as version 1 builds read it, and each appended message takes the next variant index.
#[test]
fn the_keeper_hello_is_still_frozen() {
    assert_eq!(
        encode(&ToKeeper::Hello {
            proto: 1,
            role: Role::Server
        })
        .expect("encode"),
        [0x00, 0x01, 0x01]
    );
    assert_eq!(
        encode(&ToKeeper::Hello {
            proto: 2,
            role: Role::Starter
        })
        .expect("encode"),
        [0x00, 0x02, 0x00]
    );
    assert_eq!(
        encode(&FromKeeper::Welcome { proto: 2 }).expect("encode"),
        [0x00, 0x02]
    );
    // The version 1 messages keep their indices (List is 5, Held is 8); the appended ones follow in order.
    assert_eq!(encode(&ToKeeper::List).expect("encode"), [0x05]);
    assert_eq!(encode(&ToKeeper::ListServers).expect("encode"), [0x09]);
    assert_eq!(
        encode(&ToKeeper::TakeTerminals { from: 3 }).expect("encode"),
        [0x08, 0x03]
    );
    assert_eq!(
        encode(&FromKeeper::Held { terminals: vec![] }).expect("encode"),
        [0x08, 0x00]
    );
    // The old server's pid, a varint: 300 is 0xac 0x02.
    assert_eq!(
        encode(&FromKeeper::HandoffChannel { old: 300 }).expect("encode"),
        [0x0a, 0xac, 0x02]
    );
    assert_eq!(encode(&FromKeeper::Busy).expect("encode"), [0x0e]);
}

#[test]
fn new_keeper_messages_round_trip() {
    for msg in &all_to()[7..] {
        let bytes = encode(msg).expect("encode");
        assert_eq!(&decode::<ToKeeper>(&bytes).expect("decode"), msg);
    }
    for msg in &all_from()[10..] {
        let bytes = encode(msg).expect("encode");
        assert_eq!(&decode::<FromKeeper>(&bytes).expect("decode"), msg);
    }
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
        let want = match msg {
            ToKeeper::Register { .. } => 2,
            ToKeeper::StartServerEnv { .. } => 1,
            _ => 0,
        };
        assert_eq!(msg.fd_count(), want, "{msg:?}");
    }
    for msg in all_from() {
        let want = match msg {
            FromKeeper::Orphan { .. } => 2,
            FromKeeper::HandoffRequested { .. } | FromKeeper::HandoffChannel { .. } => 1,
            _ => 0,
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
/// later one. The upgrade messages are appended in version 2, the start from a file, `Ended` and `HeldMore` in 3;
/// every other message is in version 1.
#[test]
fn each_message_names_the_version_it_appeared_in() {
    assert_eq!(KEEPER_PROTO, 3);
    for msg in all_to() {
        let want = if all_to()[..7].contains(&msg) {
            1
        } else if matches!(msg, ToKeeper::StartServerEnv { .. }) {
            3
        } else {
            2
        };
        assert_eq!(msg.since(), want, "{msg:?}");
    }
    for msg in all_from() {
        let want = if all_from()[..10].contains(&msg) {
            1
        } else if matches!(msg, FromKeeper::Ended { .. } | FromKeeper::HeldMore { .. }) {
            3
        } else {
            2
        };
        assert_eq!(msg.since(), want, "{msg:?}");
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
            "List",
            "ServerInfo",
            "TakeOver",
            "TakeTerminals",
            "ListServers",
            "End",
            "TakeOverResult",
            "StartServerEnv"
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
            "Held",
            "HandoffRequested",
            "HandoffChannel",
            "Server",
            "ServersDone",
            "TakeOverDone",
            "Busy",
            "Ended",
            "Ended",
            "HeldMore"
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
        exe: b"/usr/bin/witty-server".to_vec(),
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

/// The version 3 messages take the next variant indices, after the version 2 ones (`TakeOverResult` is 11,
/// `Busy` is 14).
#[test]
fn version_3_messages_take_the_next_indices() {
    let start = ToKeeper::StartServerEnv {
        exe: vec![],
        args: vec![],
        log: vec![],
    };
    assert_eq!(encode(&start).expect("encode"), [0x0c, 0x00, 0x00, 0x00]);
    assert_eq!(
        encode(&FromKeeper::Ended {
            terminal: TerminalId::from(1),
            code: None
        })
        .expect("encode"),
        [0x0f, 0x01, 0x00]
    );
    assert_eq!(
        encode(&FromKeeper::HeldMore { terminals: vec![] }).expect("encode"),
        [0x10, 0x00]
    );
}

/// `HELD_PER_PACKET` terminals at the largest values (varints at their longest) fit a packet, as a `Held` and as
/// a `HeldMore`.
#[test]
fn a_held_per_packet_of_the_largest_terminals_fits_a_packet() {
    assert_eq!(HELD_PER_PACKET, 2048);
    let terminals = vec![
        HeldTerminal {
            terminal: TerminalId::from(u64::MAX),
            server: u32::MAX,
            pid: u32::MAX,
        };
        HELD_PER_PACKET
    ];
    let held = FromKeeper::Held {
        terminals: terminals.clone(),
    };
    let more = FromKeeper::HeldMore { terminals };
    for msg in [held, more] {
        let bytes = encode(&msg).expect("encode");
        assert!(bytes.len() <= KEEPER_MAX_PACKET, "{} bytes", bytes.len());
        assert_eq!(decode::<FromKeeper>(&bytes).expect("decode"), msg);
    }
}

#[test]
fn an_environment_round_trips_through_its_file_bytes() {
    let env = vec![
        (b"HOME".to_vec(), b"/home/u".to_vec()),
        (vec![0xfe, b'X'], vec![0xff, b'=', 0x00]),
        (b"BIG".to_vec(), vec![b'x'; 100 * 1024]),
    ];
    let bytes = encode_env(&env).expect("encode");
    assert!(bytes.len() > KEEPER_MAX_PACKET, "over one packet");
    assert_eq!(decode_env(&bytes).expect("decode"), env);
    assert_eq!(
        decode_env(&encode_env(&[]).expect("encode")).expect("decode"),
        []
    );
}

#[test]
fn an_environment_over_the_cap_is_refused_and_names_it() {
    let env = vec![(b"BIG".to_vec(), vec![b'x'; KEEPER_MAX_ENV])];
    let Err(e) = encode_env(&env) else {
        panic!("encoded an environment over the cap");
    };
    assert!(matches!(e, KeeperError::EnvTooLarge { .. }));
    assert!(e.to_string().contains(&KEEPER_MAX_ENV.to_string()), "{e}");
    assert!(matches!(
        decode_env(&vec![0u8; KEEPER_MAX_ENV + 1]),
        Err(KeeperError::EnvTooLarge { .. })
    ));
    // Garbage and trailing bytes are not an environment.
    assert!(matches!(
        decode_env(&[0xff, 0xff]),
        Err(KeeperError::Malformed(_))
    ));
    let mut bytes = encode_env(&[]).expect("encode");
    bytes.push(0);
    assert!(matches!(decode_env(&bytes), Err(KeeperError::Malformed(_))));
}
