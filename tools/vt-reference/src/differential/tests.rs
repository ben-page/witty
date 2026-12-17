use vt_diff::engine::{Cell, Col, Snap};

use super::*;

/// A case with no resize, built with the default scrollback.
const PLAIN: Shape = Shape {
    narrows: false,
    scrollback: SCROLLBACK,
};

/// A case that narrows the grid, on engines built with one row of scrollback.
const NARROWS_ONE_ROW: Shape = Shape {
    narrows: true,
    scrollback: 1,
};

/// A one-line screen with `text` at the left, on a 4-column grid.
fn snap(text: &str) -> Snap {
    snap_with_history(0, text)
}

/// [`snap`] under `history` scrollback rows that hold the same text.
fn snap_with_history(history: usize, text: &str) -> Snap {
    let line = (0..4)
        .map(|i| Cell {
            text: text.chars().nth(i).unwrap_or(' ').to_string(),
            fg: Col::Named("default".into()),
            bg: Col::Named("default".into()),
            attrs: 0,
            ul: None,
        })
        .collect();
    Snap {
        history,
        lines: vec![line; history + 1],
        cursor: (0, 0),
        pending_wrap: false,
    }
}

fn seen_with_history(engine: &str, history: usize, text: &str) -> Observation {
    Observation {
        engine: engine.into(),
        result: Ok(snap_with_history(history, text)),
    }
}

fn seen(engine: &str, text: &str) -> Observation {
    Observation {
        engine: engine.into(),
        result: Ok(snap(text)),
    }
}

fn trio(name: &str, witty: &str, alacritty: &str, rio: &str) -> CaseReport {
    classify(
        name,
        PLAIN,
        &[
            seen("witty-vt", witty),
            seen("rio", rio),
            seen("alacritty", alacritty),
        ],
    )
}

const ALL: [&str; 3] = ["witty-vt", "rio", "alacritty"];

#[test]
fn report_leads_with_witty_against_agreeing_references() {
    let reports = [
        trio("agree", "abcd", "abcd", "abcd"),
        trio("matches_rio", "abcd", "wxyz", "abcd"),
        trio("matches_neither", "abcd", "wxyz", "mnop"),
        trio("witty_alone", "abcd", "zzzz", "zzzz"),
        CaseReport {
            name: "mode_47".into(),
            class: Class::ReferenceGap,
            lines: vec!["cursor: x".into()],
        },
    ];
    let text = render(&reports, &ALL);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0], "witty-vt differs from two references that agree:",
        "{text}"
    );
    assert_eq!(lines[1], "  witty_alone", "{text}");
    let heading = text.find("the references differ:").expect(&text);
    let lead = text.find("witty_alone").expect(&text);
    assert!(lead < heading, "{text}");
    for name in ["matches_rio", "matches_neither"] {
        assert!(
            text[heading..].contains(name),
            "{name} is not under the references differ: {text}"
        );
    }
    assert!(
        text[heading..].contains(
            "witty-vt differs only by a mode the references ignore (reference gap):\n  mode_47\n      cursor: x\n"
        ),
        "{text}"
    );
    assert!(text.contains("witty-vt matches rio"), "{text}");
    assert!(text.contains("witty-vt matches neither"), "{text}");
    assert!(!text.contains("agree\n"), "{text}");
    assert_eq!(reports[0].class, Class::Agree);
    assert_eq!(reports[1].class, Class::ReferencesDiffer);
    assert_eq!(reports[2].class, Class::ReferencesDiffer);
    assert_eq!(reports[3].class, Class::Lead);
    assert!(
        text.ends_with(
            "references differ: 2, reference gaps: 1, intended: 0 (engines: witty-vt, rio, alacritty)\n"
        ),
        "{text}"
    );
}

#[test]
fn a_panic_is_a_finding_and_agrees_with_nothing() {
    let panicked = |engine: &str| Observation {
        engine: engine.into(),
        result: Err("boom".into()),
    };
    let witty = classify(
        "j",
        PLAIN,
        &[
            panicked("witty-vt"),
            seen("rio", "a"),
            seen("alacritty", "a"),
        ],
    );
    assert_eq!(witty.class, Class::Lead);
    assert!(
        witty.lines[0].contains("witty-vt panicked: boom"),
        "{witty:?}"
    );
    let reference = classify(
        "r",
        PLAIN,
        &[
            seen("witty-vt", "a"),
            panicked("rio"),
            seen("alacritty", "a"),
        ],
    );
    assert_eq!(reference.class, Class::ReferencesDiffer);
    let both = classify(
        "b",
        PLAIN,
        &[
            seen("witty-vt", "a"),
            panicked("rio"),
            panicked("alacritty"),
        ],
    );
    assert_eq!(both.class, Class::ReferencesDiffer);
}

#[test]
fn two_engines_define_the_classes_by_what_is_left() {
    // witty-vt and one reference: any difference is a lead.
    let one = classify("o", PLAIN, &[seen("witty-vt", "a"), seen("rio", "b")]);
    assert_eq!(one.class, Class::Lead);
    assert_eq!(
        classify("o", PLAIN, &[seen("witty-vt", "a"), seen("rio", "a")]).class,
        Class::Agree
    );
    // Two references only: they agree or differ.
    assert_eq!(
        classify("r", PLAIN, &[seen("rio", "a"), seen("alacritty", "b")]).class,
        Class::ReferencesDiffer
    );
    assert_eq!(
        classify("r", PLAIN, &[seen("rio", "a"), seen("alacritty", "a")]).class,
        Class::Agree
    );
    let text = render(&[one], &["witty-vt", "rio"]);
    assert!(
        text.starts_with("witty-vt differs from the one reference:"),
        "{text}"
    );
}

#[test]
fn witty_vt_holding_more_of_a_full_history_after_a_narrowing_is_intended() {
    let case = classify(
        "kept",
        NARROWS_ONE_ROW,
        &[
            seen_with_history("witty-vt", 3, "a"),
            seen_with_history("rio", 1, "a"),
            seen_with_history("alacritty", 1, "a"),
        ],
    );
    assert_eq!(case.class, Class::Intended, "{case:?}");
    let text = render(&[case], &ALL);
    assert!(
        text.contains("witty-vt keeps rows a reflow kept (intended):\n  kept\n"),
        "{text}"
    );
    assert!(text.contains("reference gaps: 0, intended: 1"), "{text}");
}

#[test]
fn witty_vt_holding_less_history_is_a_lead() {
    let full_at_three = Shape {
        narrows: true,
        scrollback: 3,
    };
    let case = classify(
        "lost",
        full_at_three,
        &[
            seen_with_history("witty-vt", 1, "a"),
            seen_with_history("rio", 3, "a"),
            seen_with_history("alacritty", 3, "a"),
        ],
    );
    assert_eq!(case.class, Class::Lead, "{case:?}");
}

#[test]
fn more_history_and_a_text_difference_is_a_lead_with_both_lines() {
    let case = classify(
        "both",
        NARROWS_ONE_ROW,
        &[
            seen_with_history("witty-vt", 3, "a"),
            seen_with_history("rio", 1, "b"),
            seen_with_history("alacritty", 1, "b"),
        ],
    );
    assert_eq!(case.class, Class::Lead, "{case:?}");
    assert!(
        case.lines.iter().any(|l| l.starts_with("history:")),
        "{case:?}"
    );
    assert!(case.lines.iter().any(|l| l.starts_with("text")), "{case:?}");
}

#[test]
fn more_history_without_a_narrowing_is_a_lead() {
    let case = classify(
        "no_resize",
        Shape {
            narrows: false,
            ..NARROWS_ONE_ROW
        },
        &[
            seen_with_history("witty-vt", 3, "a"),
            seen_with_history("rio", 1, "a"),
            seen_with_history("alacritty", 1, "a"),
        ],
    );
    assert_eq!(case.class, Class::Lead, "{case:?}");
}

#[test]
fn more_history_over_references_under_their_cap_is_a_lead() {
    let case = classify(
        "not_full",
        Shape {
            scrollback: 2,
            ..NARROWS_ONE_ROW
        },
        &[
            seen_with_history("witty-vt", 3, "a"),
            seen_with_history("rio", 1, "a"),
            seen_with_history("alacritty", 1, "a"),
        ],
    );
    assert_eq!(case.class, Class::Lead, "{case:?}");
}

#[test]
fn a_case_narrows_when_a_resize_leaves_fewer_columns_than_before_it() {
    let case = |steps: Vec<Step>| Case {
        name: "shape".into(),
        cols: 10,
        rows: 4,
        steps,
    };
    let narrows = |steps| Shape::of(&case(steps)).narrows;
    assert!(!narrows(vec![Step::Bytes(b"a".to_vec())]));
    assert!(!narrows(vec![Step::Resize(10, 2), Step::Resize(12, 4)]));
    assert!(narrows(vec![Step::Resize(9, 4)]));
    assert!(narrows(vec![Step::Resize(14, 4), Step::Resize(12, 4)]));
    assert_eq!(Shape::of(&case(Vec::new())).scrollback, SCROLLBACK);
}

#[test]
fn a_history_surplus_with_no_resize_on_real_engines_is_not_intended() {
    // A fuzz finding: witty-vt pushes a row on `SU` after leaving the alternate screen with `?47l`. The references
    // ignore `?47`.
    let case = Case::bytes(
        "su_after_47l",
        16,
        5,
        b"\x1b[?1049h\x1b[?47l\x1b[S".to_vec(),
    );
    assert_eq!(compare(&case, &DEFAULT_ENGINES).class, Class::ReferenceGap);
}

#[test]
fn the_fuzz_report_labels_and_counts_every_class() {
    let report = FuzzReport {
        streams: 5,
        counts: [
            (Class::Lead, 1),
            (Class::ReferencesDiffer, 1),
            (Class::ReferenceGap, 1),
            (Class::Intended, 1),
            (Class::Agree, 1),
        ]
        .into(),
        kinds: [
            ((Class::Lead, "text".to_owned()), 1),
            ((Class::ReferencesDiffer, "cursor".to_owned()), 1),
            ((Class::ReferenceGap, "attrs".to_owned()), 1),
            ((Class::Intended, "history".to_owned()), 1),
        ]
        .into(),
        examples: vec![
            (Class::Lead, "random_1".to_owned()),
            (Class::ReferencesDiffer, "random_2".to_owned()),
            (Class::ReferenceGap, "random_3".to_owned()),
            (Class::Intended, "random_4".to_owned()),
        ],
    };
    let text = report.render(&ALL);
    assert_eq!(
        text,
        "LEAD  random_1\n\
         REFS  random_2\n\
         GAP  random_3\n\
         INTENDED  random_4\n\
         streams: 5, all agree: 1, witty-vt differs from agreeing references: 1, references differ: 1, \
         reference gaps: 1, intended: 1 (engines: witty-vt, rio, alacritty)\n  \
         lead, first difference in text: 1\n  \
         references differ, first difference in cursor: 1\n  \
         reference gap, first difference in attrs: 1\n  \
         intended, first difference in history: 1\n"
    );
}

#[test]
fn a_fuzz_example_prints_the_note_of_a_lead_that_also_uses_a_gap_mode() {
    let min = Case::bytes("random_1", 15, 4, b"\x1b[?47ho".to_vec());
    let mut report = CaseReport {
        name: "random_1".into(),
        class: Class::Lead,
        lines: vec!["attrs: x\n  more".into(), "color: y".into()],
    };
    let plain = "random_1  [attrs]  first: attrs: x\n      minimal (15x4): \\x1b[?47ho";
    assert_eq!(fuzz::example(&min, &report), plain);
    report.lines.push(gap::NOTE.into());
    assert_eq!(
        fuzz::example(&min, &report),
        format!("{plain}\n      also uses modes the references ignore; differs without them")
    );
}

#[test]
fn real_engines_agree_on_plain_text() {
    let case = Case::bytes("plain", 10, 3, b"hello".to_vec());
    assert_eq!(compare(&case, &DEFAULT_ENGINES).class, Class::Agree);
}
