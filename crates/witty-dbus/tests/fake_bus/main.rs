//! The connection layer on the in-process [`FakeBus`]: every test goes through the production `Connection::over`
//! path (SASL, Hello, the reader and dispatch threads) over real socket pairs.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, unbounded};
use witty_dbus::testing::FakeBus;
use witty_dbus::{
    Connection, DbusError, MatchRule, Message, MessageType, Properties, Reply, SIGNAL_QUEUE,
    Signature, Value, error_name, name_owner_changes,
};

/// Every wait in these tests: long enough never to fire on a loaded machine, short enough to fail fast.
const WAIT: Duration = Duration::from_secs(5);

fn sig(s: &str) -> Signature {
    Signature::parse(s).unwrap()
}

fn call_to(dest: &str, path: &str, interface: &str, member: &str) -> Message {
    let mut m = Message::method_call(path, member);
    m.destination = Some(dest.into());
    m.interface = Some(interface.into());
    m
}

fn with_str(mut m: Message, s: &str) -> Message {
    m.signature = sig("s");
    m.body = vec![Value::Str(s.into())];
    m
}

fn first_str(m: &Message) -> &str {
    match m.body.first() {
        Some(Value::Str(s)) => s,
        other => panic!("expected a string body, got {other:?}"),
    }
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

mod calls;
mod lifecycle;
mod objects;
mod signals;
