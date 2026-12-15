//! Tests of the case format: steps and query steps.

use super::*;

const EVERY_STEP: &str = r#"
  { bytes = 'ab\e[1m' },
  { bytes = 'x', repeat = 3 },
  { resize = [10, 4] },
  { take_damage = true },
  { key = { key = "a", mods = ["ctrl", "shift"], kind = "release", text = "a", shifted = "A", base = "a" } },
  { key = { key = "f5" } },
  { paste = 'text\e[201~' },
  { commit = 'é' },
  { focus = "in" },
  { focus = "out" },
  { mouse = { kind = "press", button = "left", row = 0, col = 4, mods = [] } },
  { scroll_viewport = 3 },
  { scroll_viewport = "bottom" },
  { mark = "a", at = [0, 3] },
  { mark = "b", at = [-1, 2] },
  { text = { from = [0, 0], to = "a", block = false }, result = 'ab\ncd' },
  { search = { pattern = "ab", from = [0, 0], backward = true, regex = true, case = "insensitive" }, result = [[0, 0], [0, 1]] },
  { search = { pattern = "zz", from = "b" }, result = "none" },
  { span = { kind = "word", at = [0, 1], word_chars = "-_" }, result = [[0, 0], [0, 4]] },
  { prompt = { from = [5, 0], backward = true }, result = [2, 0] },
  { command_output = { at = [3, 0] }, result = "none" },
"#;

/// The steps [`EVERY_STEP`] parses to.
fn expected_steps() -> Vec<SpecStep> {
    let cell = |row, col| At::Cell(row, col);
    vec![
        SpecStep::Bytes(b"ab\x1b[1m".to_vec()),
        SpecStep::Bytes(b"xxx".to_vec()),
        SpecStep::Resize(10, 4),
        SpecStep::TakeDamage,
        SpecStep::Key(KeyEvent {
            key: Key::Char('a'),
            mods: Modifiers::CTRL | Modifiers::SHIFT,
            kind: KeyKind::Release,
            text: "a".into(),
            shifted: Some('A'),
            base_layout: Some('a'),
        }),
        SpecStep::Key(KeyEvent {
            key: Key::Named(NamedKey::F(5)),
            mods: Modifiers::empty(),
            kind: KeyKind::Press,
            text: String::new(),
            shifted: None,
            base_layout: None,
        }),
        SpecStep::Paste("text\x1b[201~".into()),
        SpecStep::Commit("é".into()),
        SpecStep::Focus(true),
        SpecStep::Focus(false),
        SpecStep::Mouse(MouseEvent {
            kind: MouseKind::Press,
            button: MouseButton::Left,
            row: 0,
            col: 4,
            mods: Modifiers::empty(),
        }),
        SpecStep::ScrollViewport(ViewportScroll::By(3)),
        SpecStep::ScrollViewport(ViewportScroll::Bottom),
        SpecStep::Mark {
            name: "a".into(),
            at: (0, 3),
        },
        SpecStep::Mark {
            name: "b".into(),
            at: (-1, 2),
        },
        SpecStep::Query {
            query: Query::Text {
                from: cell(0, 0),
                to: At::Mark("a".into()),
                block: false,
            },
            result: QueryResult::Text("ab\ncd".into()),
        },
        SpecStep::Query {
            query: Query::Search {
                pattern: "ab".into(),
                from: cell(0, 0),
                backward: true,
                regex: true,
                case: CaseMode::Insensitive,
            },
            result: QueryResult::Range((0, 0), (0, 1)),
        },
        SpecStep::Query {
            query: Query::Search {
                pattern: "zz".into(),
                from: At::Mark("b".into()),
                backward: false,
                regex: false,
                case: CaseMode::Smart,
            },
            result: QueryResult::None,
        },
        SpecStep::Query {
            query: Query::Span {
                kind: SpanKind::Word,
                at: cell(0, 1),
                word_chars: "-_".into(),
            },
            result: QueryResult::Range((0, 0), (0, 4)),
        },
        SpecStep::Query {
            query: Query::Prompt {
                from: cell(5, 0),
                backward: true,
            },
            result: QueryResult::Point((2, 0)),
        },
        SpecStep::Query {
            query: Query::CommandOutput { at: cell(3, 0) },
            result: QueryResult::None,
        },
    ]
}

#[test]
fn parses_every_step_kind() {
    let case = parse_one(&doc(
        "config = { scrollback = 100, replies_off = [\"status\"], kitty_keyboard = false }",
        EVERY_STEP,
        "cursor = [0, 0]",
    ));
    assert_eq!(
        case.config,
        CaseConfig {
            scrollback: Some(100),
            replies_off: vec![ReplyKind::Status],
            kitty_keyboard: Some(false),
        }
    );
    assert_eq!(case.steps, expected_steps());
}

#[test]
fn a_step_with_two_actions_is_an_error() {
    for steps in [
        "{ bytes = 'a', resize = [1, 1] }",
        "{ take_damage = true, focus = \"in\" }",
        "{ repeat = 2 }",
        "{ bytes = 'a', at = [0, 0] }",
        "{ resize = [2, 2], repeat = 2 }",
        "{ bytes = 'a', repeat = 0 }",
        "{ mark = \"a\" }",
        "{ take_damage = false }",
    ] {
        let message = err_message(parse_file("t.toml", &doc("", steps, "cursor = [0, 0]")));
        assert!(message.contains("\"c\""), "{steps}: {message}");
    }
}

#[test]
fn result_belongs_to_query_steps_only() {
    let query = "{ text = { from = [0, 0], to = [0, 1] } }";
    let with_result = "{ text = { from = [0, 0], to = [0, 1] }, result = 'ab' }";
    assert!(
        err_message(parse_file("t.toml", &doc("", query, "cursor = [0, 0]"))).contains("result")
    );
    let message = err_message(parse_file(
        "t.toml",
        &doc("", "{ bytes = 'a', result = 'ab' }", "cursor = [0, 0]"),
    ));
    assert!(message.contains("result"), "{message}");
    assert!(parse_file("t.toml", &doc("", with_result, "cursor = [0, 0]")).is_ok());
}

#[test]
fn a_result_must_fit_its_query() {
    for step in [
        r"{ text = { from = [0, 0], to = [0, 1] }, result = [0, 1] }",
        r#"{ search = { pattern = "a", from = [0, 0] }, result = 'a' }"#,
        r#"{ span = { kind = "line", at = [0, 0] }, result = "none" }"#,
        r"{ prompt = { from = [0, 0] }, result = [[0, 0], [0, 1]] }",
        r"{ command_output = { at = [0, 0] }, result = [1, 2] }",
    ] {
        assert!(
            parse_file("t.toml", &doc("", step, "cursor = [0, 0]")).is_err(),
            "{step}"
        );
    }
}

#[test]
fn undefined_or_duplicate_marks_are_errors() {
    let text_from_b =
        r#"{ mark = "a", at = [0, 0] }, { text = { from = "b", to = "a" }, result = '' }"#;
    let before_use =
        r#"{ text = { from = "a", to = [0, 1] }, result = '' }, { mark = "a", at = [0, 0] }"#;
    let twice = r#"{ mark = "a", at = [0, 0] }, { mark = "a", at = [0, 1] }"#;
    for (steps, expect, word) in [
        (text_from_b, "cursor = [0, 0]", "\"b\""),
        (before_use, "cursor = [0, 0]", "\"a\""),
        (twice, "cursor = [0, 0]", "\"a\""),
        (
            r#"{ mark = "a", at = [0, 0] }"#,
            "positions = { z = \"gone\" }",
            "\"z\"",
        ),
    ] {
        let message = err_message(parse_file("t.toml", &doc("", steps, expect)));
        assert!(message.contains(word), "{steps}: {message}");
    }
}

#[test]
fn a_query_step_alone_satisfies_expect() {
    let query = r"{ text = { from = [0, 0], to = [0, 1] }, result = '' }";
    assert!(parse_file("t.toml", &doc("", query, "")).is_ok());
    assert!(err_message(parse_file("t.toml", &doc("", "{ bytes = 'a' }", ""))).contains("expect"));
}
