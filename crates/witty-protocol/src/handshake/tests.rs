#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::WireText;
use std::cell::RefCell;
use std::collections::VecDeque;

/// What the handshake did, in order.
#[derive(Debug, PartialEq)]
enum Step {
    Sent(ClientMsg),
    Read,
}

/// A server's side of one handshake: how many sends succeed (the rest fail with `fail_with`), and what each read
/// returns.
struct Script {
    sends_ok: usize,
    fail_with: io::ErrorKind,
    replies: VecDeque<io::Result<Option<ServerMsg>>>,
}

impl Script {
    fn replying(replies: Vec<io::Result<Option<ServerMsg>>>) -> Self {
        Self {
            sends_ok: usize::MAX,
            fail_with: io::ErrorKind::BrokenPipe,
            replies: replies.into(),
        }
    }

    fn sends_ok(mut self, n: usize) -> Self {
        self.sends_ok = n;
        self
    }

    fn failing_with(mut self, kind: io::ErrorKind) -> Self {
        self.fail_with = kind;
        self
    }
}

fn hello() -> ClientHello {
    ClientHello {
        client_version: "1.2.3".into(),
        attach: AttachTo::Workspace(5.into()),
        launch: Some(LaunchSpec {
            command: [WireText::cut("claude")].into(),
            ..LaunchSpec::default()
        }),
        env: ClientEnv {
            display: Some(WireText::cut(":0")),
            ..ClientEnv::default()
        },
    }
}

/// Runs the handshake against `script` with two closures over it; returns the outcome and the steps taken.
fn run(script: Script, supported: &[u32]) -> (Result<Welcomed, HandshakeError>, Vec<Step>) {
    let steps = RefCell::new(Vec::new());
    let Script {
        mut sends_ok,
        fail_with,
        mut replies,
    } = script;
    let result = client_handshake(
        |m| {
            steps.borrow_mut().push(Step::Sent(m.clone()));
            if sends_ok == 0 {
                return Err(fail_with.into());
            }
            sends_ok -= 1;
            Ok(())
        },
        || {
            steps.borrow_mut().push(Step::Read);
            replies.pop_front().expect("the handshake read once")
        },
        hello(),
        supported,
    );
    (result, steps.into_inner())
}

fn welcome(proto: u32) -> ServerMsg {
    ServerMsg::Welcome {
        proto,
        server_version: "0.9.0".into(),
    }
}

fn refusal() -> ServerMsg {
    ServerMsg::Incompatible {
        server_proto: PROTO_VERSION + 1,
        server_version: "9.9.9".into(),
    }
}

#[test]
fn hello_then_attach_then_welcome() {
    let (result, steps) = run(
        Script::replying(vec![Ok(Some(welcome(PROTO_VERSION)))]),
        &[PROTO_VERSION],
    );
    assert_eq!(
        result.unwrap(),
        Welcomed {
            proto: PROTO_VERSION,
            server_version: "0.9.0".into()
        }
    );
    let ClientHello {
        attach,
        launch,
        env,
        ..
    } = hello();
    assert_eq!(
        steps,
        vec![
            Step::Sent(ClientMsg::Hello {
                proto: PROTO_VERSION,
                client_version: "1.2.3".into(),
            }),
            Step::Read,
            Step::Sent(ClientMsg::Attach {
                to: attach,
                launch,
                env: Box::new(env),
            }),
        ]
    );
}

#[test]
fn a_client_sends_attach_only_after_an_accepted_welcome() {
    let refused = [
        welcome(PROTO_VERSION + 1),
        welcome(PROTO_VERSION - 1),
        refusal(),
    ];
    for reply in refused {
        let (result, steps) = run(
            Script::replying(vec![Ok(Some(reply.clone()))]),
            &[PROTO_VERSION],
        );
        assert!(
            matches!(result, Err(HandshakeError::Incompatible { .. })),
            "{reply:?}: {result:?}"
        );
        assert!(
            !steps
                .iter()
                .any(|s| matches!(s, Step::Sent(ClientMsg::Attach { .. }))),
            "{reply:?}: {steps:?}"
        );
    }
    // A reply that is not a `Welcome` at all is refused without an `Attach` too.
    let (result, steps) = run(
        Script::replying(vec![Ok(Some(ServerMsg::notice("hi")))]),
        &[PROTO_VERSION],
    );
    assert!(
        matches!(result, Err(HandshakeError::NotWelcome)),
        "{result:?}"
    );
    assert_eq!(steps.len(), 2, "{steps:?}");
    // An accepted `Welcome` is followed by `Attach`, after the read.
    let (result, steps) = run(
        Script::replying(vec![Ok(Some(welcome(PROTO_VERSION)))]),
        &[PROTO_VERSION],
    );
    result.unwrap();
    assert!(
        matches!(
            steps.as_slice(),
            [
                Step::Sent(ClientMsg::Hello { .. }),
                Step::Read,
                Step::Sent(ClientMsg::Attach { .. })
            ]
        ),
        "{steps:?}"
    );
}

#[test]
fn hello_announces_the_newest_supported_version_and_an_older_one_is_accepted() {
    let older = PROTO_VERSION - 3;
    let (result, steps) = run(
        Script::replying(vec![Ok(Some(welcome(older)))]),
        &[older, PROTO_VERSION],
    );
    assert_eq!(result.unwrap().proto, older);
    assert!(
        matches!(&steps[0], Step::Sent(ClientMsg::Hello { proto, .. }) if *proto == PROTO_VERSION),
        "{steps:?}"
    );
}

#[test]
fn a_long_client_version_is_cut_to_the_cap() {
    let mut long = hello();
    long.client_version = "9".repeat(crate::MAX_VERSION + 10);
    let steps = RefCell::new(Vec::new());
    let mut replies = VecDeque::from([Ok(Some(welcome(PROTO_VERSION)))]);
    client_handshake(
        |m| {
            steps.borrow_mut().push(m.clone());
            Ok(())
        },
        || replies.pop_front().unwrap(),
        long,
        &[PROTO_VERSION],
    )
    .unwrap();
    let steps = steps.into_inner();
    let Some(ClientMsg::Hello { client_version, .. }) = steps.first() else {
        panic!("{steps:?}");
    };
    assert_eq!(client_version.len(), crate::MAX_VERSION);
}

#[test]
fn a_refusal_outranks_a_failed_write() {
    // The server refused and closed: `Hello` meets a broken pipe, and the refusal still wins.
    let (result, steps) = run(
        Script::replying(vec![Ok(Some(refusal()))]).sends_ok(0),
        &[PROTO_VERSION],
    );
    assert!(
        matches!(&result, Err(HandshakeError::Incompatible { server_proto, server_version })
            if *server_proto == PROTO_VERSION + 1 && server_version == "9.9.9"),
        "{result:?}"
    );
    // Nothing is written after a failed write.
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert_eq!(steps.last(), Some(&Step::Read));
    // A reset on the read behind a failed write is still a hang-up.
    let (result, _) = run(
        Script::replying(vec![Err(io::ErrorKind::ConnectionReset.into())]).sends_ok(0),
        &[PROTO_VERSION],
    );
    assert!(matches!(result, Err(HandshakeError::HungUp)), "{result:?}");
    // A welcome does not: the server never got the `Hello`.
    let (result, _) = run(
        Script::replying(vec![Ok(Some(welcome(PROTO_VERSION)))]).sends_ok(0),
        &[PROTO_VERSION],
    );
    assert!(matches!(result, Err(HandshakeError::HungUp)), "{result:?}");
    // A write that fails for another reason than a hang-up is reported at once, with nothing read.
    let (result, steps) = run(
        Script::replying(vec![Ok(Some(refusal()))])
            .sends_ok(0)
            .failing_with(io::ErrorKind::InvalidData),
        &[PROTO_VERSION],
    );
    assert!(
        matches!(&result, Err(HandshakeError::Io(e)) if e.kind() == io::ErrorKind::InvalidData),
        "{result:?}"
    );
    assert!(!steps.contains(&Step::Read), "{steps:?}");
}

#[test]
fn a_welcome_at_an_unsupported_version_is_incompatible() {
    for proto in [PROTO_VERSION - 1, PROTO_VERSION + 1] {
        let (result, _) = run(
            Script::replying(vec![Ok(Some(welcome(proto)))]),
            &[PROTO_VERSION],
        );
        assert!(
            matches!(&result, Err(HandshakeError::Incompatible { server_proto, server_version })
                if *server_proto == proto && server_version == "0.9.0"),
            "{proto}: {result:?}"
        );
    }
    let (result, _) = run(
        Script::replying(vec![Ok(Some(refusal()))]),
        &[PROTO_VERSION],
    );
    assert!(
        matches!(result, Err(HandshakeError::Incompatible { .. })),
        "{result:?}"
    );
}

#[test]
fn anything_but_welcome_is_refused() {
    for first in [
        ServerMsg::notice("hi"),
        ServerMsg::WindowClosed,
        ServerMsg::HandedOff,
        ServerMsg::NeedsYou { count: 1 },
    ] {
        let (result, steps) = run(
            Script::replying(vec![Ok(Some(first.clone()))]),
            &[PROTO_VERSION],
        );
        assert!(
            matches!(result, Err(HandshakeError::NotWelcome)),
            "{first:?}: {result:?}"
        );
        assert_eq!(
            steps.iter().filter(|s| **s == Step::Read).count(),
            1,
            "one message is read"
        );
    }
}

#[test]
fn a_hang_up_is_reported() {
    let hang_ups = [
        Ok(None),
        Err(io::ErrorKind::UnexpectedEof.into()),
        Err(io::ErrorKind::ConnectionReset.into()),
        Err(io::ErrorKind::ConnectionAborted.into()),
    ];
    for reply in hang_ups {
        let what = format!("{reply:?}");
        let (result, _) = run(Script::replying(vec![reply]), &[PROTO_VERSION]);
        assert!(
            matches!(result, Err(HandshakeError::HungUp)),
            "{what}: {result:?}"
        );
    }
    // A broken pipe on the first write, then a clean end of stream.
    let (result, _) = run(
        Script::replying(vec![Ok(None)]).sends_ok(0),
        &[PROTO_VERSION],
    );
    assert!(matches!(result, Err(HandshakeError::HungUp)), "{result:?}");
    // A read timeout is not a hang-up: the error is kept for the caller to name.
    let (result, _) = run(
        Script::replying(vec![Err(io::ErrorKind::WouldBlock.into())]),
        &[PROTO_VERSION],
    );
    assert!(
        matches!(&result, Err(HandshakeError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock),
        "{result:?}"
    );
}

#[test]
fn a_failed_attach_write_after_welcome_is_a_hang_up() {
    let (result, steps) = run(
        Script::replying(vec![Ok(Some(welcome(PROTO_VERSION)))]).sends_ok(1),
        &[PROTO_VERSION],
    );
    assert!(matches!(result, Err(HandshakeError::HungUp)), "{result:?}");
    assert_eq!(steps.len(), 3, "{steps:?}");
}
