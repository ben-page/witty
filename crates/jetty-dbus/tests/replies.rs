//! Replies the client cannot read, on the in-process [`FakeBus`]: the waiting call fails at once with the reason
//! instead of waiting for its timeout.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, unbounded};
use jetty_dbus::testing::{FakeBus, FakePeer};
use jetty_dbus::{Connection, DbusError, MAX_MESSAGE, Message, Reply, Signature, Value};

/// Every wait in these tests: long enough never to fire on a loaded machine, short enough to fail fast.
const WAIT: Duration = Duration::from_secs(5);
/// The held call's timeout: far longer than the test may take, so only a failed reply can end the call in time.
const CALL_TIMEOUT: Duration = Duration::from_secs(60);

fn sig(s: &str) -> Signature {
    Signature::parse(s).unwrap()
}

/// A peer handler that forwards every call it gets to a channel and answers `Echo` with its argument; anything
/// else gets `Ignore` (no reply) so the test can answer later through `send`.
fn recording_echo() -> (
    impl FnMut(&Message) -> Reply + Send + 'static,
    Receiver<Message>,
) {
    let (tx, rx) = unbounded();
    let handler = move |m: &Message| {
        tx.send(m.clone()).unwrap();
        if m.member.as_deref() == Some("Echo") {
            Reply::Ok(m.signature.clone(), m.body.clone())
        } else {
            Reply::Ignore
        }
    };
    (handler, rx)
}

/// Makes a `Hold` call from `c` to `peer` (which records it) and answers it with the frame `reply(serial)` builds from the
/// held call's serial, written raw to `c`. Returns what the call returned, and how long it took.
fn call_answered_raw(
    bus: &FakeBus,
    peer: &FakePeer,
    c: &Connection,
    reply: impl FnOnce(u32) -> Vec<u8> + Send,
) -> (Result<Message, DbusError>, Duration) {
    let (handler, calls) = recording_echo();
    peer.handle("/svc", handler);
    let mut hold = Message::method_call("/svc", "Hold");
    hold.destination = Some(peer.name().into());
    thread::scope(|s| {
        s.spawn(|| {
            let received = calls.recv_timeout(WAIT).unwrap();
            bus.send_raw(c.unique_name(), &reply(received.serial));
        });
        let started = Instant::now();
        let result = c.call(hold, CALL_TIMEOUT);
        (result, started.elapsed())
    })
}

/// A method return to `serial` whose body is `ay` of `n` bytes.
fn big_reply(serial: u32, to: &str, n: usize) -> Vec<u8> {
    let mut m = Message::method_return(serial);
    m.serial = 99;
    m.destination = Some(to.into());
    m.signature = sig("ay");
    m.body = vec![Value::Bytes(Vec::new())];
    let mut bytes = m.encode().unwrap();
    // Patch the array length and the body length, then append the bytes: the encoder caps arrays itself.
    let array_at = bytes.len() - 4;
    bytes[array_at..].copy_from_slice(&u32::try_from(n).unwrap().to_le_bytes());
    bytes[4..8].copy_from_slice(&u32::try_from(4 + n).unwrap().to_le_bytes());
    bytes.resize(bytes.len() + n, 0xAB);
    bytes
}

/// A method return to `serial` whose `b` body holds 2, which is no boolean.
fn undecodable_reply(serial: u32, to: &str) -> Vec<u8> {
    let mut m = Message::method_return(serial);
    m.serial = 99;
    m.destination = Some(to.into());
    m.signature = sig("b");
    m.body = vec![Value::Bool(true)];
    let mut bytes = m.encode().unwrap();
    let last = bytes.len() - 4;
    bytes[last] = 2;
    bytes
}

#[test]
fn an_oversized_reply_fails_the_call_at_once() {
    let bus = FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    let c = bus.connect();
    let to = c.unique_name().to_owned();
    let (result, took) = call_answered_raw(&bus, &peer, &c, |serial| {
        big_reply(serial, &to, MAX_MESSAGE + 4096)
    });
    assert!(
        matches!(
            result,
            Err(DbusError::TooLarge {
                what: "reply length",
                ..
            })
        ),
        "{result:?} after {took:?}"
    );
    assert!(took < WAIT, "the call waited {took:?}");
    // The stream stayed in step: the next call is answered.
    assert!(jetty_dbus::name_has_owner(&c, "org.example.Svc").unwrap());
}

#[test]
fn an_undecodable_reply_fails_the_call_with_its_error() {
    let bus = FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    let c = bus.connect();
    let to = c.unique_name().to_owned();
    let expected = Message::decode(&undecodable_reply(1, &to)).unwrap_err();
    assert!(matches!(expected, DbusError::Malformed(_)), "{expected:?}");
    let (result, took) =
        call_answered_raw(&bus, &peer, &c, |serial| undecodable_reply(serial, &to));
    let err = result.unwrap_err();
    assert!(
        matches!(err, DbusError::Malformed(_)),
        "{err:?} after {took:?}"
    );
    assert!(took < WAIT, "the call waited {took:?}");
    assert_eq!(err.to_string(), expected.to_string());
    assert!(jetty_dbus::name_has_owner(&c, "org.example.Svc").unwrap());
}
