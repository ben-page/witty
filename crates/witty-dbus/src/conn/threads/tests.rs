//! The reader thread's frame handling and its end guard.

use std::fmt::Debug;
use std::sync::Mutex;

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Metadata, span};

use super::super::drops::DropLog;
use super::super::shared::Subscription;
use super::*;
use crate::MatchRule;

#[test]
fn a_panicking_reader_still_ends_the_connection() {
    let (shared, _peer) = Shared::for_test(1);
    let (tx, rx) = crossbeam_channel::bounded(1);
    lock(&shared.state).pending.insert(5, tx);
    let unwound = catch_unwind(AssertUnwindSafe(|| {
        let _guard = EndGuard {
            shared: &shared,
            why: None,
        };
        panic!("a routing bug");
    }));
    assert!(unwound.is_err());
    assert!(lock(&shared.state).closed, "the connection ended");
    assert!(
        rx.recv().is_err(),
        "the pending call failed instead of waiting for its timeout"
    );
}

#[test]
fn frames_over_the_cap_are_discarded_and_garbage_is_an_error() {
    let mut m = Message::signal("/a", "org.example.I", "M");
    m.serial = 1;
    let small = m.encode().unwrap();
    // A frame claiming MAX_MESSAGE + 8 bytes of body, then the small one.
    let mut big = small.clone();
    let body = u32::try_from(MAX_MESSAGE + 8).unwrap();
    big[4..8].copy_from_slice(&body.to_le_bytes());
    big.resize(small.len() + MAX_MESSAGE + 8, 0);
    let mut stream = big.clone();
    stream.extend(&small);
    let mut reader = stream.as_slice();
    assert!(
        matches!(read_frame(&mut reader), Ok(Frame::Skipped { len: n, .. }) if n == big.len() as u64)
    );
    assert!(matches!(read_frame(&mut reader), Ok(Frame::Message(b)) if b == small));
    assert!(matches!(
        read_frame(&mut reader),
        Err(DbusError::Disconnected)
    ));

    // Over the specification's largest message: the stream is broken.
    let mut huge = small.clone();
    huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        read_frame(&mut huge.as_slice()),
        Err(DbusError::TooLarge { .. })
    ));
    let mut garbage = small.clone();
    garbage[0] = b'x';
    assert!(matches!(
        read_frame(&mut garbage.as_slice()),
        Err(DbusError::Malformed(_))
    ));
    // A frame cut short is the stream ending.
    assert!(matches!(
        read_frame(&mut &small[..20]),
        Err(DbusError::Disconnected)
    ));
}

#[test]
fn a_too_large_reply_is_skipped_with_its_serial() {
    let mut reply = Message::method_return(7);
    reply.serial = 1;
    let small = reply.encode().unwrap();
    // A reply claiming MAX_MESSAGE + 8 bytes of body, then the small one.
    let mut big = small.clone();
    let body = u32::try_from(MAX_MESSAGE + 8).unwrap();
    big[4..8].copy_from_slice(&body.to_le_bytes());
    big.resize(small.len() + MAX_MESSAGE + 8, 0);
    let mut stream = big.clone();
    stream.extend(&small);
    let mut reader = stream.as_slice();
    assert!(matches!(
        read_frame(&mut reader),
        Ok(Frame::Skipped { len, reply_serial: Some(7) }) if len == big.len() as u64
    ));
    assert!(matches!(read_frame(&mut reader), Ok(Frame::Message(b)) if b == small));
}

/// One recorded log event: its level, its message and its `dropped` field.
type Logged = (Level, String, Option<u64>);

/// A `tracing` subscriber that records every event, for the duration of one test thread's closure.
struct Recorder(Arc<Mutex<Vec<Logged>>>);

impl tracing::Subscriber for Recorder {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn event(&self, event: &Event<'_>) {
        #[derive(Default)]
        struct Fields(String, Option<u64>);
        impl Visit for Fields {
            fn record_u64(&mut self, field: &Field, value: u64) {
                if field.name() == "dropped" {
                    self.1 = Some(value);
                }
            }
            fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        let level = *event.metadata().level();
        self.0.lock().unwrap().push((level, fields.0, fields.1));
    }
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
}

#[test]
fn an_ignored_signal_does_not_end_a_drop_run() {
    let (shared, _peer) = Shared::for_test(1);
    // The sink's answer is the signal's member: a full queue, an ignored signal, or a queued one.
    let sink = Box::new(|m: &Message| match m.member.as_deref() {
        Some("Full") => Delivery::Full,
        Some("Ignored") => Delivery::Ignored,
        _ => Delivery::Delivered,
    });
    lock(&shared.state).subscriptions.push(Subscription {
        id: 0,
        rule: MatchRule::new(),
        sink,
        drops: DropLog::default(),
    });
    let logged = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::with_default(Recorder(Arc::clone(&logged)), || {
        for member in [
            "Full", "Ignored", "Full", "Ignored", "Full", "Queued", "Ignored",
        ] {
            deliver(&shared, &Message::signal("/a", "org.example.I", member));
        }
    });
    let logged: Vec<_> = logged
        .lock()
        .unwrap()
        .iter()
        .filter(|(level, ..)| *level <= Level::INFO)
        .map(|(level, _, dropped)| (*level, *dropped))
        .collect();
    assert_eq!(
        logged,
        [(Level::WARN, None), (Level::INFO, Some(3))],
        "one warning for the run, then its count once a signal is queued"
    );
}
