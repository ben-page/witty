use vt_diff::engine::{Cell, Col, Snap};

use super::*;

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

fn trio(name: &str, jetty: &str, alacritty: &str, rio: &str) -> CaseReport {
    classify(
        name,
        &[
            seen("jetty-vt", jetty),
            seen("rio", rio),
            seen("alacritty", alacritty),
        ],
    )
}

const ALL: [&str; 3] = ["jetty-vt", "rio", "alacritty"];

#[test]
fn report_leads_with_jetty_against_agreeing_references() {
    let reports = [
        trio("agree", "abcd", "abcd", "abcd"),
        trio("matches_rio", "abcd", "wxyz", "abcd"),
        trio("matches_neither", "abcd", "wxyz", "mnop"),
        trio("jetty_alone", "abcd", "zzzz", "zzzz"),
    ];
    let text = render(&reports, &ALL);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines[0], "jetty-vt differs from two references that agree:",
        "{text}"
    );
    assert_eq!(lines[1], "  jetty_alone", "{text}");
    let heading = text.find("the references differ:").expect(&text);
    let lead = text.find("jetty_alone").expect(&text);
    assert!(lead < heading, "{text}");
    for name in ["matches_rio", "matches_neither"] {
        assert!(
            text[heading..].contains(name),
            "{name} is not under the references differ: {text}"
        );
    }
    assert!(text.contains("jetty-vt matches rio"), "{text}");
    assert!(text.contains("jetty-vt matches neither"), "{text}");
    assert!(!text.contains("agree\n"), "{text}");
    assert_eq!(reports[0].class, Class::Agree);
    assert_eq!(reports[1].class, Class::ReferencesDiffer);
    assert_eq!(reports[2].class, Class::ReferencesDiffer);
    assert_eq!(reports[3].class, Class::Lead);
    assert!(
        text.ends_with("references differ: 2, intended: 0 (engines: jetty-vt, rio, alacritty)\n"),
        "{text}"
    );
}

#[test]
fn a_panic_is_a_finding_and_agrees_with_nothing() {
    let panicked = |engine: &str| Observation {
        engine: engine.into(),
        result: Err("boom".into()),
    };
    let jetty = classify(
        "j",
        &[
            panicked("jetty-vt"),
            seen("rio", "a"),
            seen("alacritty", "a"),
        ],
    );
    assert_eq!(jetty.class, Class::Lead);
    assert!(
        jetty.lines[0].contains("jetty-vt panicked: boom"),
        "{jetty:?}"
    );
    let reference = classify(
        "r",
        &[
            seen("jetty-vt", "a"),
            panicked("rio"),
            seen("alacritty", "a"),
        ],
    );
    assert_eq!(reference.class, Class::ReferencesDiffer);
    let both = classify(
        "b",
        &[
            seen("jetty-vt", "a"),
            panicked("rio"),
            panicked("alacritty"),
        ],
    );
    assert_eq!(both.class, Class::ReferencesDiffer);
}

#[test]
fn two_engines_define_the_classes_by_what_is_left() {
    // jetty-vt and one reference: any difference is a lead.
    let one = classify("o", &[seen("jetty-vt", "a"), seen("rio", "b")]);
    assert_eq!(one.class, Class::Lead);
    assert_eq!(
        classify("o", &[seen("jetty-vt", "a"), seen("rio", "a")]).class,
        Class::Agree
    );
    // Two references only: they agree or differ.
    assert_eq!(
        classify("r", &[seen("rio", "a"), seen("alacritty", "b")]).class,
        Class::ReferencesDiffer
    );
    assert_eq!(
        classify("r", &[seen("rio", "a"), seen("alacritty", "a")]).class,
        Class::Agree
    );
    let text = render(&[one], &["jetty-vt", "rio"]);
    assert!(
        text.starts_with("jetty-vt differs from the one reference:"),
        "{text}"
    );
}

#[test]
fn jetty_vt_holding_more_history_is_intended() {
    let case = classify(
        "kept",
        &[
            seen_with_history("jetty-vt", 3, "a"),
            seen_with_history("rio", 1, "a"),
            seen_with_history("alacritty", 1, "a"),
        ],
    );
    assert_eq!(case.class, Class::Intended, "{case:?}");
    let text = render(&[case], &ALL);
    assert!(
        text.contains("jetty-vt keeps rows a reflow kept (intended):\n  kept\n"),
        "{text}"
    );
    assert!(text.contains("intended: 1"), "{text}");
}

#[test]
fn jetty_vt_holding_less_history_is_a_lead() {
    let case = classify(
        "lost",
        &[
            seen_with_history("jetty-vt", 1, "a"),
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
        &[
            seen_with_history("jetty-vt", 3, "a"),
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
fn real_engines_agree_on_plain_text() {
    let case = Case::bytes("plain", 10, 3, b"hello".to_vec());
    assert_eq!(compare(&case, &DEFAULT_ENGINES).class, Class::Agree);
}
