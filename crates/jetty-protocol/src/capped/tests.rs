use super::*;
use crate::{MAX_ARG, MAX_TITLE};
use serde::{Deserialize, Deserializer, Serialize};

fn encode<T: Serialize + ?Sized>(v: &T) -> Vec<u8> {
    postcard::to_allocvec(v).expect("encodes")
}

thread_local! {
    static READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A byte that counts how many of it were decoded.
struct Counted;

impl<'de> Deserialize<'de> for Counted {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        u8::deserialize(d)?;
        READ.set(READ.get() + 1);
        Ok(Self)
    }
}

fn decode<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> postcard::Result<T> {
    postcard::from_bytes(bytes)
}

#[test]
fn a_name_cuts_on_a_character_boundary() {
    // Characters, not bytes: 300 two-byte characters keep 256 of them (512 bytes).
    let long = "é".repeat(MAX_TITLE + 44);
    let name = WireName::cut(long.as_str());
    assert_eq!(name.chars().count(), MAX_TITLE);
    assert!(name.chars().all(|c| c == 'é'));
    // An owned string is cut in place, to the same text.
    assert_eq!(WireName::cut(long.clone()), name);
    // At the cap nothing is cut; a refusing name refuses one over.
    let at = "日".repeat(MAX_TITLE);
    assert_eq!(WireName::cut(at.as_str()), at);
    assert_eq!(WireName::try_new(at.as_str()).map(String::from), Ok(at));
    assert_eq!(
        WireName::try_new(long.as_str()),
        Err(CapError::TooLarge {
            field: "name",
            limit: MAX_TITLE,
            actual: MAX_TITLE + 44,
        })
    );
}

#[test]
fn a_text_cuts_on_a_character_boundary() {
    // Bytes: the cut at 5 falls inside the third two-byte character, so it keeps two (4 bytes).
    let text = WireText::<5>::cut("ééé");
    assert_eq!(text, "éé");
    // A four-byte character the cut falls inside of is dropped whole.
    assert_eq!(WireText::<5>::cut("a🦀🦀"), "a🦀");
    assert_eq!(WireText::<5>::cut(String::from("abcdef")), "abcde");
    assert_eq!(WireText::<5>::cut("abcde"), "abcde");
    assert_eq!(
        WireText::<5>::try_new("abcde").map(String::from),
        Ok("abcde".to_owned())
    );
    assert_eq!(
        WireText::<5>::try_new("abcdef"),
        Err(CapError::TooLarge {
            field: "text",
            limit: 5,
            actual: 6,
        })
    );
}

#[test]
fn a_path_over_the_cap_is_absent() {
    let at = "p".repeat(MAX_ARG);
    assert_eq!(WirePath::new(at.as_str()).as_deref(), Some(at.as_str()));
    assert_eq!(WirePath::new(at.clone() + "p"), None);
}

#[test]
fn a_list_cuts_or_refuses_over_the_cap() {
    assert_eq!(WireVec::<u8, 2>::cut(vec![1, 2, 3]), vec![1, 2]);
    assert_eq!(
        WireVec::<u8, 2>::try_new(vec![1, 2]).map(Vec::from),
        Ok(vec![1, 2])
    );
    assert_eq!(
        WireVec::<u8, 2>::try_new(vec![1, 2, 3]),
        Err(CapError::TooLarge {
            field: "list",
            limit: 2,
            actual: 3,
        })
    );
    let from_array: WireVec<u8, 2> = [7, 8].into();
    assert_eq!(from_array, [7, 8]);
}

#[test]
fn decoding_over_the_cap_is_refused() {
    let refused = |r: postcard::Result<()>| assert_eq!(r, Err(postcard::Error::SerdeDeCustom));
    // Text: bytes, characters, a path, each at the cap and one over.
    let at = encode("abcde");
    assert_eq!(
        decode::<WireText<5>>(&at).map(String::from),
        Ok("abcde".to_owned())
    );
    refused(decode::<WireText<4>>(&at).map(drop));
    let chars = encode("ééé");
    assert_eq!(
        decode::<WireChars<3>>(&chars).map(String::from),
        Ok("ééé".to_owned())
    );
    refused(decode::<WireChars<2>>(&chars).map(drop));
    let path = "p".repeat(MAX_ARG);
    assert!(decode::<WirePath>(&encode(path.as_str())).is_ok());
    refused(decode::<WirePath>(&encode((path + "p").as_str())).map(drop));
    // A list: at the cap, one over, and a claim over the cap whose elements are not there.
    let list = encode(&vec![1u8, 2, 3]);
    assert_eq!(
        decode::<WireVec<u8, 3>>(&list).map(Vec::from),
        Ok(vec![1, 2, 3])
    );
    refused(decode::<WireVec<u8, 2>>(&list).map(drop));
    // A claim over the cap, its elements present: refused by the claim before any element is read.
    let mut claim = encode(&vec![0u8; 200]);
    READ.set(0);
    refused(decode::<WireVec<Counted, 2>>(&claim).map(drop));
    assert_eq!(READ.get(), 0, "no element read");
    // A claim at the cap, its elements present, decodes them all.
    claim.truncate(3);
    claim[0] = 2;
    assert_eq!(
        decode::<WireVec<Counted, 2>>(&claim).map(|v| v.len()),
        Ok(2)
    );
    assert_eq!(READ.get(), 2);
    // A claim larger than the bytes left gives postcard no hint, so the list counts while it reads: elements that
    // take a byte each run out first, as malformed.
    assert_eq!(
        decode::<WireVec<u8, 2>>(&[0xff, 0xff, 0xff, 0xff, 0x0f, 1]).map(drop),
        Err(postcard::Error::DeserializeUnexpectedEnd)
    );
    // Elements that take no bytes never run out: a claim of 5 with nothing after it gives no hint (5 is over the
    // 0 bytes left), and the count refuses the third element.
    crate::capped::clear_refusal();
    refused(decode::<WireVec<(), 2>>(&[0x05]).map(drop));
    assert_eq!(
        crate::capped::take_refusal(),
        Some(CapError::TooLarge {
            field: "list",
            limit: 2,
            actual: 3,
        }),
        "refused by the count, not the claim (which would say 5)"
    );
    // Lists of capped text nest.
    let names = encode(&vec!["ab", "cdé"]);
    assert!(decode::<WireVec<WireChars<3>, 2>>(&names).is_ok());
    refused(decode::<WireVec<WireChars<2>, 2>>(&names).map(drop));
}

#[test]
fn a_capped_value_encodes_as_the_plain_one() {
    let s = "日本 ok";
    assert_eq!(encode(&WireName::cut(s)), encode(s));
    assert_eq!(encode(&WireText::<64>::cut(s)), encode(s));
    assert_eq!(encode(&WirePath::new(s).expect("fits")), encode(s));
    assert_eq!(encode(&Some(WireName::cut(s))), encode(&Some(s)));
    let v = vec![String::from("a"), String::from("bc")];
    let capped: WireVec<WireName, 4> =
        WireVec::cut(v.iter().map(|s| WireName::cut(s.as_str())).collect());
    assert_eq!(encode(&capped), encode(&v));
    assert_eq!(
        encode(&WireVec::<u8, 4>::default()),
        encode(&Vec::<u8>::new())
    );
    // And each decodes back to itself.
    assert_eq!(decode::<WireVec<WireName, 4>>(&encode(&v)), Ok(capped));
}
