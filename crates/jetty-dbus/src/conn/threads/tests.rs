//! The reader thread's frame handling and its end guard.

use super::*;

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
