use super::*;

#[test]
fn text_is_plain_capped_and_escaped() {
    let (s, b) = notification_text(
        "a<b>&\x1b[31m",
        "Needs you",
        Some("a<b>&\x1b[31m"),
        "ws",
        true,
    );
    assert_eq!(s, "a<b>&[31m", "the summary is plain text");
    assert_eq!(b, "Needs you\na&lt;b&gt;&amp;[31m\nws");
    let (s, b) = notification_text(
        "a<b>&\x1b[31m",
        "Needs you",
        Some("a<b>&\x1b[31m"),
        "ws",
        false,
    );
    assert_eq!(s, "a<b>&[31m");
    assert_eq!(b, "Needs you\na<b>&[31m\nws");
    let long = "x".repeat(5000);
    let (_, b) = notification_text("t", "Done", Some(&long), "ws", true);
    let msg = b.lines().nth(1).unwrap_or_default();
    assert_eq!(msg.chars().count(), 201);
    assert!(msg.ends_with('…'));
    assert_eq!(b.lines().last(), Some("ws"));
    let (_, b) = notification_text("t", "Done", None, "ws", true);
    assert_eq!(b, "Done\nws");
}

#[test]
fn spoofing_characters_never_reach_a_label_or_a_body() {
    let all = "\u{61c}\u{200e}\u{200f}\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}\
               \u{200b}\u{200c}\u{200d}\u{2060}\u{feff}";
    assert_eq!(clean(all, 60), "");
    assert_eq!(clean("a\u{2028}b\u{2029}c", 60), "a b c");
    let spaced: String = "x"
        .chars()
        .cycle()
        .take(60)
        .flat_map(|c| [c, '\u{202e}', '\u{200b}'])
        .collect();
    assert_eq!(
        clean(&spaced, 60),
        "x".repeat(60),
        "controls do not count toward the cap"
    );
    let (s, b) = notification_text(all, "Needs you", Some(all), &format!("w{all}s"), false);
    assert_eq!(s, "Jetty", "an empty summary falls back");
    assert_eq!(b, "Needs you\nws");
    // A program's own title of only such characters falls back to the terminal's title.
    let (mut p, t0) = primed(StatusView::Working);
    let v = one(vec![term(1, StatusView::Working)]);
    let a = p.on_program(&program(1, Some(all), "ok"), &v, &settings(), t0);
    let NotifyAction::Show { summary, body, .. } = &a[0] else {
        panic!("{a:?}")
    };
    assert!(!summary.is_empty(), "the fallback title is used");
    assert!(!summary.contains('\u{202e}') && !body.contains('\u{200b}'));
    let a = p.on_program(
        &program(1, Some("Bu\u{202e}ild"), "o\u{200d}k"),
        &v,
        &settings(),
        t0,
    );
    let NotifyAction::Show { summary, body, .. } = &a[0] else {
        panic!("{a:?}")
    };
    assert_eq!(summary, "Build");
    assert!(body.starts_with("ok"), "{body}");
}

#[test]
fn summary_falls_back_to_terminal_title_then_jetty() {
    let (mut p, t0) = primed(StatusView::Idle);
    let v = one(vec![term(1, StatusView::Idle)]);
    let a = p.on_program(&program(1, Some("\x1b\x07"), "b"), &v, &settings(), t0);
    let NotifyAction::Show { summary, .. } = &a[0] else {
        panic!("{a:?}")
    };
    assert_eq!(summary, "t1");
    let v = one(vec![with(term(1, StatusView::Idle), |t| {
        t.title = jetty_protocol::WireName::default();
    })]);
    let a = p.on_program(&program(1, None, "b"), &v, &settings(), t0);
    let NotifyAction::Show { summary, .. } = &a[0] else {
        panic!("{a:?}")
    };
    assert_eq!(summary, "Jetty");
    assert_eq!(notification_text("", "Done", None, "w", false).0, "Jetty");
}

#[test]
fn whitespace_only_text_falls_back() {
    let (s, b) = notification_text(" \t\n ", "Needs you", Some(" \n "), "w", false);
    assert_eq!(s, "Jetty");
    assert_eq!(b, "Needs you\nw", "a blank message gives no line");
    let (s, b) = notification_text(" ok ", "Done", Some(" ok "), " w ", false);
    assert_eq!(s, "ok");
    assert_eq!(b, "Done\nok\nw");
    // A program's own title of only a wide space falls back to the terminal's title.
    let (mut p, t0) = primed(StatusView::Working);
    let v = one(vec![term(1, StatusView::Working)]);
    let a = p.on_program(&program(1, Some("\u{3000}"), "b"), &v, &settings(), t0);
    let NotifyAction::Show { summary, .. } = &a[0] else {
        panic!("{a:?}")
    };
    assert_eq!(summary, "t1");
}

#[test]
fn a_cut_never_ends_in_a_space() {
    assert_eq!(clean(&("a".repeat(99) + "   b"), 100), "a".repeat(99) + "…");
    assert_eq!(clean(&("a".to_owned() + &" ".repeat(200) + "b"), 100), "a…");
    assert_eq!(
        clean(&("   ".to_owned() + &"x".repeat(100)), 100),
        "x".repeat(100),
        "leading whitespace does not count toward the cap"
    );
    assert_eq!(
        clean(&("a".repeat(100) + "  "), 100),
        "a".repeat(100),
        "only whitespace lies beyond the cap: no cut"
    );
    assert_eq!(clean("\u{200b} \u{200b}", 100), "");
}

#[test]
fn multibyte_text_is_capped_by_characters() {
    for c in ["é", "🦀"] {
        let out = clean(&c.repeat(300), 100);
        assert_eq!(out, c.repeat(100) + "…");
        assert_eq!(out.chars().count(), 101);
        assert!(std::str::from_utf8(out.as_bytes()).is_ok());
    }
}
