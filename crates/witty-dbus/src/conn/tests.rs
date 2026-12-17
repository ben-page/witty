//! The connection's serials and its pending calls.

use super::*;

#[test]
fn serials_skip_zero() {
    let (shared, _peer) = Shared::for_test(u32::MAX);
    assert_eq!(shared.next_serial(), u32::MAX);
    assert_eq!(shared.next_serial(), 1);
}

#[cfg(feature = "testing")]
#[test]
fn a_timed_out_call_leaves_no_pending_entry() {
    let bus = crate::testing::FakeBus::new();
    let peer = bus.peer("org.example.Svc");
    peer.handle("/svc", |_: &Message| crate::Reply::Ignore);
    let c = bus.connect();
    let mut m = Message::method_call("/svc", "Hold");
    m.destination = Some("org.example.Svc".into());
    let err = c.call(m, Duration::from_millis(50)).unwrap_err();
    assert!(matches!(err, DbusError::Timeout(_)), "{err:?}");
    assert!(lock(&c.shared().state).pending.is_empty());
}
