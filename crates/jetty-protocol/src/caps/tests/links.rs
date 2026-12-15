//! The decode caps on a `Link`.

use super::*;

#[test]
fn over_cap_link_fields_are_refused_while_decoding() {
    // A `Link` is its variant index, the terminal, the request, then `Some` and a `LinkView`: its ranges, then its
    // target (the variant, then the string). Plain values encode it with fields over their caps.
    let index = postcard::to_allocvec(&ServerMsg::Link {
        term: term(),
        request: 1,
        link: None,
    })
    .expect("encodes")[0];
    let decode = |bytes: Vec<u8>| postcard::from_bytes::<ServerMsg>(&bytes);
    let link = |ranges: usize, url: usize| {
        let view = (
            vec![crate::PosRange::default(); ranges],
            (0u8, "u".repeat(url)),
        );
        postcard::to_allocvec(&(index, term(), 1u32, Some(view))).expect("encodes")
    };
    assert!(decode(link(MAX_LINK_RANGES, MAX_LINK_BYTES)).is_ok());
    assert_eq!(
        decode(link(MAX_LINK_RANGES + 1, 1)),
        Err(postcard::Error::SerdeDeCustom)
    );
    assert_eq!(
        decode(link(1, MAX_LINK_BYTES + 1)),
        Err(postcard::Error::SerdeDeCustom)
    );
}

#[test]
fn every_link_target_kind_is_capped_while_decoding() {
    // A `Link` carries its target as the variant index, then its fields: `File` is the path, then the line and
    // column. The other kinds are one string.
    let index = postcard::to_allocvec(&ServerMsg::Link {
        term: term(),
        request: 1,
        link: None,
    })
    .expect("encodes")[0];
    let decode = |kind: u8, len: usize| {
        let text = "t".repeat(len);
        let mut bytes =
            postcard::to_allocvec(&(index, term(), 1u32, Some(vec![crate::PosRange::default()])))
                .expect("encodes");
        bytes.extend(
            match kind {
                1 => postcard::to_allocvec(&(kind, text, Some(3u32), None::<u32>)),
                _ => postcard::to_allocvec(&(kind, text)),
            }
            .expect("encodes"),
        );
        postcard::from_bytes::<ServerMsg>(&bytes)
    };
    for (kind, name) in [(1, "File"), (2, "RefusedScheme"), (3, "RefusedHost")] {
        assert!(decode(kind, MAX_LINK_BYTES).is_ok(), "{name} at the cap");
        assert_eq!(
            decode(kind, MAX_LINK_BYTES + 1),
            Err(postcard::Error::SerdeDeCustom),
            "{name} one over"
        );
    }
}
