use vt_diff::engine::Snap;

use super::*;
use crate::differential::{DEFAULT_ENGINES, LINES_PER_CASE, compare, observe};

fn bytes(stream: &[u8]) -> Step {
    Step::Bytes(stream.to_vec())
}

/// A case on a 15x4 grid.
fn case(steps: Vec<Step>) -> Case {
    Case {
        name: "gap".into(),
        cols: 15,
        rows: 4,
        steps,
    }
}

fn report(class: Class, lines: &[&str]) -> CaseReport {
    CaseReport {
        name: "gap".into(),
        class,
        lines: lines.iter().map(|l| (*l).to_owned()).collect(),
    }
}

#[test]
fn neutralized_replaces_only_gap_modes_in_dec_set_and_reset() {
    let replaced: [(Vec<Step>, Vec<Step>); 7] = [
        (vec![bytes(b"\x1b[?47h")], vec![bytes(b"\x1b[?99h")]),
        (
            vec![bytes(b"\x1b[?1049;47;7l")],
            vec![bytes(b"\x1b[?1049;99;7l")],
        ),
        (
            vec![bytes(b"\x1b[?1047;1048h")],
            vec![bytes(b"\x1b[?9999;9999h")],
        ),
        (vec![bytes(b"\x1b[?047h")], vec![bytes(b"\x1b[?999h")]),
        (
            vec![bytes(b"\x1b[?4"), Step::Resize(9, 4), bytes(b"7h")],
            vec![bytes(b"\x1b[?9"), Step::Resize(9, 4), bytes(b"9h")],
        ),
        // Text around a sequence, and a broken-off sequence before it, stay as they are.
        (
            vec![bytes(b"47\x1b[?47\x1b[?47h47")],
            vec![bytes(b"47\x1b[?47\x1b[?99h47")],
        ),
        (
            vec![bytes(b"\x1b[?47h"), bytes(b"a\x1b[?1048l")],
            vec![bytes(b"\x1b[?99h"), bytes(b"a\x1b[?9999l")],
        ),
    ];
    for (steps, expected) in replaced {
        let before = case(steps);
        let after = neutralized(&before).unwrap_or_else(|| panic!("no gap mode in {before:?}"));
        assert_eq!(
            format!("{after:?}"),
            format!("{:?}", case(expected)),
            "from {before:?}"
        );
    }
    for stream in [
        &b"\x1b[47h"[..],
        b"\x1b[?147h",
        b"\x1b[?1049h",
        b"\x1b[?47$p",
        b"\x1b[?47:1h",
        b"\x1b[?47",
        b"47h",
    ] {
        let before = case(vec![bytes(stream)]);
        let after = neutralized(&before);
        assert!(after.is_none(), "from {before:?} to {after:?}");
    }
}

#[test]
fn a_replay_decides_what_a_lead_is() {
    let full: Vec<String> = (0..LINES_PER_CASE)
        .map(|i| format!("text {i}: x"))
        .collect();
    let full: Vec<&str> = full.iter().map(String::as_str).collect();
    let full_and_note: Vec<&str> = full.iter().copied().chain([NOTE]).collect();
    let lead = || report(Class::Lead, &["history: witty-vt 1 rio 0"]);
    for (replay, expected) in [
        (
            report(Class::Agree, &[]),
            report(Class::ReferenceGap, &["history: witty-vt 1 rio 0"]),
        ),
        (
            report(Class::Intended, &["history: witty-vt 9 rio 8"]),
            report(Class::ReferenceGap, &["history: witty-vt 1 rio 0"]),
        ),
        (
            report(Class::Lead, &["attrs: y"]),
            report(Class::Lead, &["attrs: y", NOTE]),
        ),
        (
            report(Class::Lead, &full),
            report(Class::Lead, &full_and_note),
        ),
        (
            report(
                Class::ReferencesDiffer,
                &["witty-vt matches rio", "cursor: z"],
            ),
            lead(),
        ),
    ] {
        let name = format!("{replay:?}");
        assert_eq!(settle(lead(), replay), expected, "replay: {name}");
    }
}

#[test]
fn the_references_ignore_every_gap_mode() {
    for n in GAP_MODES {
        let used = case(vec![Step::Bytes(
            format!("ab\x1b[2;2H\x1b[?{n}hcd\x1b[?{n}lef").into_bytes(),
        )]);
        let plain = neutralized(&used).expect("the stream sets a gap mode");
        let seen = |kind, case: &Case| -> Snap {
            observe(kind, case)
                .result
                .unwrap_or_else(|m| panic!("{kind:?} panicked on ?{n}: {m}"))
        };
        for kind in EngineKind::REFERENCES {
            let diff = Snap::diff(&seen(kind, &used), &seen(kind, &plain), "used", "plain");
            assert!(diff.is_empty(), "{} acts on ?{n}: {diff:?}", kind.name());
        }
        let witty = EngineKind::WittyVt;
        let diff = Snap::diff(&seen(witty, &used), &seen(witty, &plain), "used", "plain");
        assert!(!diff.is_empty(), "the stream does not show ?{n}");
        let agreed = compare(&plain, &DEFAULT_ENGINES);
        assert_eq!(agreed.class, Class::Agree, "?{n}: {agreed:?}");
    }
}

#[test]
fn a_difference_only_a_gap_mode_explains_is_a_reference_gap() {
    let found = compare(
        &case(vec![bytes(b"\x1b[?1049h\x1b[?47l\x1b[S")]),
        &DEFAULT_ENGINES,
    );
    assert_eq!(found.class, Class::ReferenceGap, "{found:?}");
    assert!(found.lines[0].starts_with("history:"), "{found:?}");
}

#[test]
fn a_real_difference_beside_a_gap_mode_is_still_a_lead() {
    let found = compare(
        &case(vec![bytes(b"\x1b[?47h\x1b[?47l\x1b[1m\x1b#8o")]),
        &DEFAULT_ENGINES,
    );
    assert_eq!(found.class, Class::Lead, "{found:?}");
    assert!(found.lines[0].starts_with("attrs:"), "{found:?}");
    assert_eq!(found.lines.last().map(String::as_str), Some(NOTE));
}

#[test]
fn a_witty_vt_panic_in_a_stream_with_a_gap_mode_is_a_lead() {
    let blank = || Snap {
        history: 0,
        lines: Vec::new(),
        cursor: (0, 0),
        pending_wrap: false,
    };
    let seen = |witty: Result<Snap, String>| -> Vec<Observation> {
        [
            (EngineKind::WittyVt, witty),
            (EngineKind::Rio, Ok(blank())),
            (EngineKind::Alacritty, Ok(blank())),
        ]
        .into_iter()
        .map(|(kind, result)| Observation {
            engine: kind.name().to_owned(),
            result,
        })
        .collect()
    };
    let stream = case(vec![bytes(b"\x1b[?47h")]);
    // Without the mode every engine agrees, so a replay would call the panic a gap.
    let found = judge(&stream, &seen(Err("boom".into())), |_| seen(Ok(blank())));
    assert_eq!(found.class, Class::Lead, "{found:?}");
    assert_eq!(found.lines, ["panic: witty-vt panicked: boom"]);
    // The same replay does settle a lead that is no panic.
    let moved = Snap {
        cursor: (0, 1),
        ..blank()
    };
    let found = judge(&stream, &seen(Ok(moved)), |_| seen(Ok(blank())));
    assert_eq!(found.class, Class::ReferenceGap, "{found:?}");
}
