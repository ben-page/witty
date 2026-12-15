//! The keeper starter's tests.

#![allow(clippy::expect_used)]

use std::time::Duration;

use jetty_platform::seq_listen_at;

use super::*;

/// A packet the starter cannot read (a newer keeper's message, say) is skipped: the answer after it is read.
#[test]
fn a_packet_the_starter_cannot_read_is_skipped() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("keeper.sock");
    let listener = seq_listen_at(&path).expect("listen");
    let starter = seq_connect_at(&path).expect("connect");
    let keeper = listener.accept().expect("accept");
    send_with_fds(&keeper, &[0x7f, 0x01], &[]).expect("send");
    let answer = encode(&FromKeeper::Started { pid: 7 }).expect("encode");
    send_with_fds(&keeper, &answer, &[]).expect("send");
    let mut buf = vec![0u8; KEEPER_MAX_PACKET];
    let deadline = Instant::now() + Duration::from_secs(10);
    match recv_by(&starter, &mut buf, deadline) {
        Ok(Waited::Msg(FromKeeper::Started { pid: 7 })) => {}
        Ok(Waited::Msg(other)) => panic!("read {}", other.name()),
        Ok(_) => panic!("no message"),
        Err(e) => panic!("{e:#}"),
    }
}
