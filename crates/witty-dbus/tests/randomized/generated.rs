//! Generated values: the round trip, and messages mutated until the decoder refuses them.

use super::*;

#[test]
fn random_values_round_trip() {
    let seed = seed(0x0d0b_0001);
    let mut rng = StdRng::seed_from_u64(seed);
    for case in 0..CASES {
        let (s, values) = gen_body(&mut rng);
        let ctx = format!("seed {seed} case {case} signature {:?}", s.as_str());
        let mut out = Vec::new();
        encode_body(&values, &s, &mut out).unwrap_or_else(|e| panic!("{ctx}: encode: {e}"));
        let back = decode_body(&out, false, &s).unwrap_or_else(|e| panic!("{ctx}: decode: {e}"));
        assert_eq!(back, values, "{ctx}");

        let mut big = Vec::new();
        encode_body_big_endian(&values, &s, &mut big)
            .unwrap_or_else(|e| panic!("{ctx}: big-endian encode: {e}"));
        let back =
            decode_body(&big, true, &s).unwrap_or_else(|e| panic!("{ctx}: big-endian decode: {e}"));
        assert_eq!(back, values, "{ctx}: big-endian");

        let serial = u32::try_from(case).unwrap() + 1;
        let m = gen_message(&mut rng, serial);
        let bytes = m
            .encode()
            .unwrap_or_else(|e| panic!("{ctx}: message encode: {e}"));
        assert_eq!(Message::needed(&bytes).unwrap(), Some(bytes.len()), "{ctx}");
        let (back, used) =
            Message::decode(&bytes).unwrap_or_else(|e| panic!("{ctx}: message decode: {e}"));
        assert_eq!(used, bytes.len(), "{ctx}");
        assert_eq!(back, m, "{ctx}");
    }
}

/// Values a hostile peer would put in a length or count field.
const NASTY_U32: &[u32] = &[
    0,
    1,
    7,
    8,
    0xFF,
    0xFFFF,
    0x0010_0000,
    0x4000_0000,
    0x7FFF_FFFF,
    0xFFFF_FFF0,
    u32::MAX,
];

fn mutate(rng: &mut StdRng, bytes: &mut Vec<u8>) {
    match rng.random_range(0..7) {
        0 if !bytes.is_empty() => {
            let i = rng.random_range(0..bytes.len());
            bytes[i] ^= 1 << rng.random_range(0..8);
        }
        1 => {
            let i = rng.random_range(0..=bytes.len());
            bytes.insert(i, rng.random());
        }
        2 if !bytes.is_empty() => {
            let i = rng.random_range(0..bytes.len());
            bytes.remove(i);
        }
        3 => {
            let n = rng.random_range(0..=bytes.len());
            bytes.truncate(n);
        }
        4 if bytes.len() >= 4 => {
            // A 4-aligned word: lengths and counts live there.
            let i = rng.random_range(0..bytes.len() / 4) * 4;
            let v = NASTY_U32[rng.random_range(0..NASTY_U32.len())];
            bytes[i..i + 4].copy_from_slice(&v.to_le_bytes());
        }
        5 if !bytes.is_empty() => bytes[0] = if bytes[0] == b'l' { b'B' } else { b'l' },
        _ if !bytes.is_empty() => {
            let i = rng.random_range(0..bytes.len());
            bytes[i] = rng.random();
        }
        _ => bytes.push(rng.random()),
    }
}

#[test]
fn mutated_messages_never_panic() {
    let seed = seed(0x0d0b_0002);
    let mut rng = StdRng::seed_from_u64(seed);
    let (mut ok, mut err) = (0usize, 0usize);
    for case in 0..CASES {
        let serial = u32::try_from(case).unwrap() + 1;
        let m = gen_message(&mut rng, serial);
        let mut bytes = m.encode().unwrap();
        for _ in 0..rng.random_range(1..=4) {
            mutate(&mut rng, &mut bytes);
        }
        let body_sig = m.signature.clone();
        let big_endian = rng.random();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let _ = Message::needed(&bytes);
            let _ = decode_body(&bytes, big_endian, &body_sig);
            match Message::decode(&bytes) {
                Ok((decoded, used)) => {
                    assert!(used <= bytes.len());
                    // Whatever decodes is a valid message: it encodes again and reads back the same. Compared as
                    // bytes, since a mutated `d` may be NaN, which is not equal to itself.
                    let again = decoded.encode().unwrap();
                    assert_eq!(Message::decode(&again).unwrap().0.encode().unwrap(), again);
                    true
                }
                Err(_) => false,
            }
        }));
        let decoded =
            outcome.unwrap_or_else(|_| panic!("seed {seed} case {case}: panicked on {bytes:02x?}"));
        if decoded {
            ok += 1;
        } else {
            err += 1;
        }
    }
    // The mutations are meant to break most messages, not all of them.
    assert!(
        err > CASES / 2,
        "seed {seed}: only {err} of {CASES} mutations were refused"
    );
    assert!(ok > 0, "seed {seed}: no mutation survived");
}
