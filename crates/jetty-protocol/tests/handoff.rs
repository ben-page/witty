//! The takeover protocol's wire: frozen bytes, round trips, fd counts and the chunk cap.
#![allow(clippy::expect_used)]

use jetty_protocol::handoff::{
    TAKEOVER_CHUNK, TAKEOVER_MAX_FDS, TAKEOVER_MAX_PACKET, TAKEOVER_PROTO, Takeover, decode, encode,
};
use jetty_protocol::keeper::{KEEPER_MAX_PACKET, KeeperError};
use jetty_protocol::{CapError, TerminalId, WireText, WireVec};

fn text(s: &str) -> WireText<256> {
    WireText::try_new(s).expect("short text")
}

fn chunk(bytes: &[u8]) -> WireVec<u8, TAKEOVER_CHUNK> {
    WireVec::try_new(bytes.to_vec()).expect("a chunk within the cap")
}

fn all() -> Vec<Takeover> {
    vec![
        Takeover::Hello {
            proto: TAKEOVER_PROTO,
        },
        Takeover::Welcome {
            proto: TAKEOVER_PROTO,
            build: text("0.3.0 (abc1234)"),
        },
        Takeover::Refused { proto: 7 },
        Takeover::Layout {
            chunk: chunk(b"layout bytes"),
            last: false,
        },
        Takeover::Layout {
            chunk: chunk(&[]),
            last: true,
        },
        Takeover::Screen {
            terminal: TerminalId::from(5),
            chunk: chunk(&[0x1b, b'[', b'm', 0xff, 0x00]),
            last: true,
        },
        Takeover::Listeners,
        Takeover::StateDone,
        Takeover::Ready { kept_layout: true },
        Takeover::Ready { kept_layout: false },
        Takeover::Abort {
            reason: text("the layout is newer than this build"),
        },
        Takeover::Released,
    ]
}

/// Literal bytes, written by hand and never regenerated: postcard writes the variant index, then the fields
/// (varint integers, a length-prefixed string, a bool byte). Every build keeps these forever.
#[test]
fn the_frozen_takeover_messages_keep_their_bytes() {
    let frozen: [(Takeover, &[u8]); 7] = [
        (Takeover::Hello { proto: 1 }, &[0x00, 0x01]),
        (
            Takeover::Welcome {
                proto: 1,
                build: text("ab"),
            },
            &[0x01, 0x01, 0x02, b'a', b'b'],
        ),
        (Takeover::Refused { proto: 300 }, &[0x02, 0xac, 0x02]),
        (Takeover::Ready { kept_layout: true }, &[0x07, 0x01]),
        (Takeover::Ready { kept_layout: false }, &[0x07, 0x00]),
        (Takeover::Abort { reason: text("x") }, &[0x08, 0x01, b'x']),
        (Takeover::Released, &[0x09]),
    ];
    for (msg, bytes) in frozen {
        assert_eq!(encode(&msg).expect("encode"), bytes, "{msg:?}");
        assert_eq!(decode::<Takeover>(bytes).expect("decode"), msg);
    }
}

/// The state part's variant indices sit between the frozen ones; a reorder moves the frozen indices above.
#[test]
fn the_state_messages_keep_their_variant_order() {
    let first_byte = |m: &Takeover| encode(m).expect("encode")[0];
    let all = all();
    assert_eq!(first_byte(&all[3]), 3, "Layout");
    assert_eq!(first_byte(&all[5]), 4, "Screen");
    assert_eq!(first_byte(&all[6]), 5, "Listeners");
    assert_eq!(first_byte(&all[7]), 6, "StateDone");
}

#[test]
fn every_takeover_message_round_trips() {
    for msg in all() {
        let bytes = encode(&msg).expect("encode");
        assert_eq!(decode::<Takeover>(&bytes).expect("decode"), msg);
    }
}

#[test]
fn chunks_over_the_cap_are_refused() {
    assert_eq!(TAKEOVER_CHUNK, 60 * 1024);
    assert_eq!(TAKEOVER_MAX_PACKET, 64 * 1024);
    const { assert!(TAKEOVER_CHUNK < TAKEOVER_MAX_PACKET) };
    // A whole chunk fits in a packet.
    let full = Takeover::Layout {
        chunk: chunk(&vec![0xaa; TAKEOVER_CHUNK]),
        last: false,
    };
    let bytes = encode(&full).expect("a full chunk encodes");
    assert!(bytes.len() <= TAKEOVER_MAX_PACKET);
    assert_eq!(decode::<Takeover>(&bytes).expect("decode"), full);
    // The type cannot hold one more byte.
    assert_eq!(
        WireVec::<u8, TAKEOVER_CHUNK>::try_new(vec![0; TAKEOVER_CHUNK + 1]).unwrap_err(),
        CapError::TooLarge {
            field: "list",
            limit: TAKEOVER_CHUNK,
            actual: TAKEOVER_CHUNK + 1,
        }
    );
    // A peer's packet claiming one more byte is refused at decode (Layout, then Screen).
    let over = TAKEOVER_CHUNK + 1;
    let mut layout = vec![0x03, 0x81, 0xe0, 0x03]; // variant 3, varint 61441
    layout.extend(vec![0u8; over]);
    layout.push(0x00); // last
    assert_eq!(over, 61_441);
    assert!(layout.len() <= TAKEOVER_MAX_PACKET);
    assert!(
        matches!(decode::<Takeover>(&layout), Err(KeeperError::Malformed(_))),
        "layout"
    );
    let mut screen = vec![0x04, 0x05, 0x81, 0xe0, 0x03];
    screen.extend(vec![0u8; over]);
    screen.push(0x01);
    assert!(
        matches!(decode::<Takeover>(&screen), Err(KeeperError::Malformed(_))),
        "screen"
    );
    // The same bytes one shorter decode: the cap is the only difference.
    let mut ok = vec![0x03, 0x80, 0xe0, 0x03];
    ok.extend(vec![0u8; TAKEOVER_CHUNK]);
    ok.push(0x00);
    assert!(decode::<Takeover>(&ok).is_ok());
    // A packet over the transport's cap is refused before parsing.
    assert!(matches!(
        decode::<Takeover>(&vec![0u8; KEEPER_MAX_PACKET + 1]),
        Err(KeeperError::TooLarge { .. })
    ));
}

#[test]
fn text_over_its_cap_is_refused() {
    let mut abort = vec![0x08, 0x81, 0x02]; // 257 bytes
    abort.extend(vec![b'a'; 257]);
    assert!(
        matches!(decode::<Takeover>(&abort), Err(KeeperError::Malformed(_))),
        "abort"
    );
}

#[test]
fn fd_counts_are_pinned() {
    assert_eq!(TAKEOVER_MAX_FDS, 4);
    for msg in all() {
        let want = if matches!(msg, Takeover::Listeners) {
            4
        } else {
            0
        };
        assert_eq!(msg.fd_count(), want, "{msg:?}");
        assert!(msg.fd_count() <= TAKEOVER_MAX_FDS);
    }
}
