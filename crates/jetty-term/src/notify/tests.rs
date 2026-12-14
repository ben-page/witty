use super::*;

#[test]
fn pending_text_is_capped_while_accumulating() {
    let mut osc99 = Osc99::default();
    let body = "y".repeat(1000);
    let title = "t".repeat(1000);
    for _ in 0..10 {
        assert_eq!(osc99.feed(b"i=a:d=0:p=body", body.as_bytes()), None);
        assert_eq!(osc99.feed(b"i=a:d=0", title.as_bytes()), None);
    }
    let p = &osc99.pending[0];
    assert_eq!(p.body.text.chars().count(), MAX_NOTIFY_BODY);
    assert_eq!(p.title.text.chars().count(), MAX_NOTIFY_TITLE);
}

fn text_of(n: Option<TerminalNotification>) -> (String, String) {
    let n = n.expect("a notification");
    (
        n.title().unwrap_or_default().to_owned(),
        n.body().to_owned(),
    )
}

#[test]
fn a_final_chunk_of_an_ignored_type_delivers_the_notification() {
    let mut osc99 = Osc99::default();
    assert_eq!(osc99.feed(b"i=a:d=0:p=title", b"T"), None);
    assert_eq!(osc99.feed(b"i=a:d=0:p=body", b"B"), None);
    let got = osc99.feed(b"i=a:p=buttons:u=2:o=always", b"OK");
    let n = got.expect("delivered");
    assert_eq!(n.urgency(), Some(Urgency::Critical));
    assert_eq!(n.occasion(), Some(Occasion::Always));
    assert_eq!((n.title(), n.body()), (Some("T"), "B"));
    assert!(osc99.pending.is_empty());
    // The ignored chunk adds no text, even when it is the final one.
    osc99.feed(b"i=b:d=0", b"T");
    let n = osc99.feed(b"i=b:p=icon", b"BODY").expect("delivered");
    assert_eq!((n.title(), n.body()), (Some("T"), ""));
}

#[test]
fn an_ignored_chunk_alone_delivers_nothing() {
    let mut osc99 = Osc99::default();
    assert_eq!(osc99.feed(b"p=icon", b"x"), None);
    assert_eq!(osc99.feed(b"i=a:p=icon:u=2", b"x"), None);
    assert!(osc99.pending.is_empty());
}

#[test]
fn a_non_final_ignored_chunk_with_a_new_id_opens_a_pending_entry() {
    let mut osc99 = Osc99::default();
    for id in 1..=MAX_PENDING {
        assert_eq!(osc99.feed(format!("i={id}:d=0").as_bytes(), b"T"), None);
    }
    // It adds no text, but it opens an entry for its id like any other chunk, and so evicts
    // the oldest.
    assert_eq!(osc99.feed(b"i=n:d=0:p=icon:u=2", b"x"), None);
    let ids: Vec<&[u8]> = osc99.pending.iter().map(|p| p.id.as_slice()).collect();
    assert_eq!(ids, [&b"2"[..], b"3", b"4", b"n"]);
    let p = &osc99.pending[MAX_PENDING - 1];
    assert_eq!((p.title.text.as_str(), p.body.text.as_str()), ("", ""));
    assert_eq!(p.urgency, Some(Urgency::Critical));
    // A later chunk of the id finishes it with the icon chunk's keys.
    let n = osc99.feed(b"i=n", b"Hi").expect("delivered");
    assert_eq!(
        (n.title(), n.urgency()),
        (Some("Hi"), Some(Urgency::Critical))
    );
}

#[test]
fn control_payload_types_neither_deliver_nor_complete() {
    let mut osc99 = Osc99::default();
    osc99.feed(b"i=a:d=0", b"T");
    for p in [&b"close"[..], b"alive", b"?"] {
        let mut meta = b"i=a:u=2:p=".to_vec();
        meta.extend_from_slice(p);
        assert_eq!(osc99.feed(&meta, b"x"), None);
    }
    let n = osc99.feed(b"i=a:p=body", b"B").expect("still pending");
    assert_eq!((n.title(), n.body()), (Some("T"), "B"));
    assert_eq!(n.urgency(), None);
}

#[test]
fn an_oversize_base64_payload_is_cut_before_decoding() {
    use base64::Engine as _;
    let encode = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    let mut osc99 = Osc99::default();
    let big = encode(&"x".repeat(768 * 1024));
    let (_, body) = text_of(osc99.feed(b"e=1:p=body", big.as_bytes()));
    assert_eq!(body.chars().count(), MAX_NOTIFY_BODY);
    // Invalid base64 in the kept part drops the chunk, as before.
    assert_eq!(osc99.feed(b"e=1", b"!!!!"), None);
    // Invalid base64 beyond the cut is never decoded.
    let mut late = encode(&"y".repeat(MAX_NOTIFY_TITLE * 4));
    late.push_str(&"!".repeat(100));
    let (title, _) = text_of(osc99.feed(b"e=1", late.as_bytes()));
    assert_eq!(title.chars().count(), MAX_NOTIFY_TITLE);
    // Short payloads, padded or not, are unaffected.
    let (title, _) = text_of(osc99.feed(b"e=1", encode("hi").as_bytes()));
    assert_eq!(title, "hi");
    // An ignored type decodes nothing, so even invalid base64 is harmless.
    assert_eq!(osc99.feed(b"e=1:p=icon", b"!!!!"), None);
}

#[test]
fn a_four_byte_character_at_the_cut_survives() {
    use base64::Engine as _;
    let encode = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    // Room for the title is 4 * 256 = 1024 bytes, not a multiple of 3: a cut that rounds down
    // to whole quads would split the last character.
    assert_ne!(MAX_NOTIFY_TITLE * 4 % 3, 0);
    let crab = '\u{1f980}';
    assert_eq!(crab.len_utf8(), 4);
    let mut osc99 = Osc99::default();
    let long = crab.to_string().repeat(MAX_NOTIFY_TITLE + 10);
    let (title, _) = text_of(osc99.feed(b"e=1", encode(&long).as_bytes()));
    assert_eq!(title, crab.to_string().repeat(MAX_NOTIFY_TITLE));
    // The same for a body (room 4 * 2048 bytes), in a later chunk of a pending id.
    assert_ne!(MAX_NOTIFY_BODY * 4 % 3, 0);
    assert_eq!(osc99.feed(b"i=c:d=0:p=body", b"a"), None);
    let long = crab.to_string().repeat(MAX_NOTIFY_BODY);
    let (_, body) = text_of(osc99.feed(b"i=c:e=1:p=body", encode(&long).as_bytes()));
    let want: String = std::iter::once('a')
        .chain(std::iter::repeat_n(crab, MAX_NOTIFY_BODY - 1))
        .collect();
    assert_eq!(body, want);
}

#[test]
fn a_character_cut_between_chunks_is_joined() {
    use base64::Engine as _;
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let mut osc99 = Osc99::default();
    assert_eq!(osc99.feed(b"i=a:d=0:p=body", b"caf\xc3"), None);
    let (_, body) = text_of(osc99.feed(b"i=a:p=body", b"\xa9"));
    assert_eq!(body, "caf\u{e9}");
    assert_eq!(
        osc99.feed(b"i=b:d=0:e=1", b64(b"\xf0\x9f").as_bytes()),
        None
    );
    let (title, _) = text_of(osc99.feed(b"i=b:e=1", b64(b"\xa6\x80!").as_bytes()));
    assert_eq!(title, "\u{1f980}!");
    assert!(osc99.pending.is_empty());
}

#[test]
fn a_cut_character_never_joins_another_part_or_id() {
    let mut osc99 = Osc99::default();
    assert_eq!(osc99.feed(b"i=a:d=0", b"x\xc3"), None);
    let (title, body) = text_of(osc99.feed(b"i=a:p=body", b"\xa9"));
    assert_eq!((title.as_str(), body.as_str()), ("x\u{fffd}", "\u{fffd}"));
    assert_eq!(osc99.feed(b"i=a:d=0", b"\xc3"), None);
    assert_eq!(osc99.feed(b"i=b:d=0", b"\xa9"), None);
    let (title, _) = text_of(osc99.feed(b"i=a", b""));
    assert_eq!(title, "\u{fffd}");
    let (title, _) = text_of(osc99.feed(b"i=b", b""));
    assert_eq!(title, "\u{fffd}");
}

#[test]
fn an_unfinished_character_at_the_end_is_one_replacement() {
    let mut osc99 = Osc99::default();
    assert_eq!(osc99.feed(b"i=a:d=0", b"x\xe2\x82"), None);
    assert_eq!(osc99.pending[0].title.utf8.len, 2);
    let (title, _) = text_of(osc99.feed(b"i=a", b""));
    assert_eq!(title, "x\u{fffd}");
    assert_eq!(osc99.feed(b"i=b:d=0", b"\xc3"), None);
    let (title, _) = text_of(osc99.feed(b"i=b", b"A"));
    assert_eq!(title, "\u{fffd}A");
    let (title, _) = text_of(osc99.feed(b"i=c", b"a\xffb"));
    assert_eq!(title, "a\u{fffd}b");
}

#[test]
fn a_final_chunk_of_an_unknown_type_completes_its_id() {
    let mut osc99 = Osc99::default();
    assert_eq!(osc99.feed(b"i=a:d=0", b"T"), None);
    let n = osc99.feed(b"i=a:p=future:u=2", b"x").expect("delivered");
    assert_eq!((n.title(), n.body()), (Some("T"), ""));
    assert_eq!(n.urgency(), Some(Urgency::Critical));
    assert!(osc99.pending.is_empty());
    // Alone, it has no text to deliver.
    assert_eq!(osc99.feed(b"p=future", b"x"), None);
    // Not final, it opens an entry like `icon` and evicts the oldest.
    for id in 1..=MAX_PENDING {
        assert_eq!(osc99.feed(format!("i={id}:d=0").as_bytes(), b"T"), None);
    }
    assert_eq!(osc99.feed(b"i=n:d=0:p=future", b"x"), None);
    let ids: Vec<&[u8]> = osc99.pending.iter().map(|p| p.id.as_slice()).collect();
    assert_eq!(ids, [&b"2"[..], b"3", b"4", b"n"]);
}

fn b64(b: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(b)
}

fn b64_unpadded(b: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(b)
}

/// Multi-byte UTF-8 of every length, so a cut group also cuts characters.
const SPLIT_TEXT: &str = "h\u{e9}llo w\u{f6}rld \u{1f980} done";

#[test]
fn a_base64_group_cut_between_two_chunks_is_joined() {
    for encoded in [
        b64(SPLIT_TEXT.as_bytes()),
        b64_unpadded(SPLIT_TEXT.as_bytes()),
    ] {
        for at in 0..=encoded.len() {
            let (first, last) = encoded.split_at(at);
            let mut osc99 = Osc99::default();
            assert_eq!(osc99.feed(b"i=a:d=0:e=1", first.as_bytes()), None);
            let (title, _) = text_of(osc99.feed(b"i=a:e=1", last.as_bytes()));
            assert_eq!(title, SPLIT_TEXT, "title {encoded} cut at {at}");
            assert_eq!(osc99.feed(b"i=b:d=0:e=1:p=body", first.as_bytes()), None);
            let (_, body) = text_of(osc99.feed(b"i=b:e=1:p=body", last.as_bytes()));
            assert_eq!(body, SPLIT_TEXT, "body {encoded} cut at {at}");
        }
    }
}

#[test]
fn a_base64_text_cut_three_ways_mid_group_is_joined() {
    let encoded = b64(SPLIT_TEXT.as_bytes());
    let mid_group = (1..encoded.len()).filter(|i| i % 4 != 0);
    for i in mid_group.clone() {
        for j in mid_group.clone().filter(|&j| j > i) {
            let mut osc99 = Osc99::default();
            assert_eq!(osc99.feed(b"i=a:d=0:e=1", &encoded.as_bytes()[..i]), None);
            assert_eq!(osc99.feed(b"i=a:d=0:e=1", &encoded.as_bytes()[i..j]), None);
            let (title, _) = text_of(osc99.feed(b"i=a:e=1", &encoded.as_bytes()[j..]));
            assert_eq!(title, SPLIT_TEXT, "cut at {i} and {j}");
        }
    }
}

#[test]
fn padded_chunks_encoded_one_by_one_are_joined() {
    let bytes = SPLIT_TEXT.as_bytes();
    for at in 0..=bytes.len() {
        let mut osc99 = Osc99::default();
        assert_eq!(
            osc99.feed(b"i=a:d=0:e=1", b64(&bytes[..at]).as_bytes()),
            None
        );
        let (title, _) = text_of(osc99.feed(b"i=a:e=1", b64(&bytes[at..]).as_bytes()));
        assert_eq!(title, SPLIT_TEXT, "cut at byte {at}");
    }
}

#[test]
fn an_unpadded_final_chunk_completes_a_carried_group() {
    let mut osc99 = Osc99::default();
    // "aGVsbG8" is "hello" unpadded; "b" waits for "G8".
    assert_eq!(osc99.feed(b"i=a:d=0:e=1", b"aGVsb"), None);
    let (title, _) = text_of(osc99.feed(b"i=a:e=1", b"G8"));
    assert_eq!(title, "hello");
}

#[test]
fn an_invalid_chunk_is_dropped_and_clears_the_carried_group() {
    let mut osc99 = Osc99::default();
    assert_eq!(osc99.feed(b"i=a:d=0:e=1", b"aGVsb"), None);
    assert_eq!(osc99.feed(b"i=a:d=0:e=1", b"!!!!"), None);
    // "aGk=" decodes from a fresh group: the carried "b" is gone.
    let (title, _) = text_of(osc99.feed(b"i=a:e=1", b"aGk="));
    assert_eq!(title, "helhi");
}

#[test]
fn an_unencoded_chunk_flushes_a_carried_group_first() {
    let mut osc99 = Osc99::default();
    // "aGVsbA" is "hell" unpadded: "hel", then "bA" (an "l") carried across two chunks.
    assert_eq!(osc99.feed(b"i=a:d=0:e=1", b"aGVsb"), None);
    assert_eq!(osc99.feed(b"i=a:d=0:e=1", b"A"), None);
    let (title, _) = text_of(osc99.feed(b"i=a", b"o!"));
    assert_eq!(title, "hello!");
}

#[test]
fn completing_on_another_part_flushes_a_carried_group() {
    let mut osc99 = Osc99::default();
    // "Y2Fmw6k" is "caf\xc3\xa9" unpadded: the flushed "w6k" completes the "é".
    assert_eq!(osc99.feed(b"i=a:d=0:e=1", b"Y2Fmw"), None);
    assert_eq!(osc99.feed(b"i=a:d=0:e=1", b"6k"), None);
    let (title, body) = text_of(osc99.feed(b"i=a:p=body", b"B"));
    assert_eq!((title.as_str(), body.as_str()), ("caf\u{e9}", "B"));
    // "Y2Fm4oI" is "caf\xe2\x82" unpadded: the flushed "4oI" leaves the "€" cut.
    assert_eq!(osc99.feed(b"i=b:d=0:e=1", b"Y2Fm4"), None);
    assert_eq!(osc99.feed(b"i=b:d=0:e=1", b"oI"), None);
    let (title, body) = text_of(osc99.feed(b"i=b:p=body", b"B"));
    assert_eq!((title.as_str(), body.as_str()), ("caf\u{fffd}", "B"));
}

#[test]
fn an_oversize_joined_text_is_cut_to_the_room() {
    let text = format!("hi{}", "x".repeat(MAX_NOTIFY_TITLE * 8));
    let encoded = b64(text.as_bytes());
    let mut osc99 = Osc99::default();
    // "aG" waits; the rest of the text joins it and is cut to the room.
    assert_eq!(osc99.feed(b"i=a:d=0:e=1", &encoded.as_bytes()[..2]), None);
    assert_eq!(osc99.feed(b"i=a:d=0:e=1", &encoded.as_bytes()[2..]), None);
    assert_eq!(osc99.pending[0].title.base64.len, 0);
    let (title, _) = text_of(osc99.feed(b"i=a:e=1", b"aGk="));
    assert_eq!(
        title,
        text.chars().take(MAX_NOTIFY_TITLE).collect::<String>()
    );
}
