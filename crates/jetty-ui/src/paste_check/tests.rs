use super::*;
use jetty_protocol::MAX_PASTE;

fn defaults() -> PasteSettings {
    PasteSettings::default()
}

fn sent(text: &str) -> PasteCheck {
    PasteCheck::Send(check_paste(text).unwrap())
}

fn asked(text: &str, reasons: Vec<PasteReason>) -> PasteCheck {
    PasteCheck::Ask {
        text: check_paste(text).unwrap(),
        reasons,
    }
}

fn plain(text: &str, bracketed: bool, s: &PasteSettings) -> PasteCheck {
    check(text, PasteKind::Plain, bracketed, s).unwrap()
}

fn raw(text: &str, bracketed: bool, s: &PasteSettings) -> PasteCheck {
    check(text, PasteKind::Raw, bracketed, s).unwrap()
}

/// Settings with every ordinary check off.
fn quiet() -> PasteSettings {
    let mut s = defaults();
    s.confirm_line_breaks = false;
    s.confirm_over_kib = 0;
    s
}

fn controls(count: usize, names: &[&'static str], more: bool) -> PasteReason {
    PasteReason::Controls {
        count,
        names: names.to_vec(),
        more,
    }
}

#[test]
fn single_line_with_final_newline_is_trimmed_and_sent() {
    for text in ["ls -la\n", "ls -la\r\n", "ls -la\r"] {
        assert_eq!(plain(text, false, &defaults()), sent("ls -la"), "{text:?}");
    }
}

#[test]
fn only_a_line_break_trims_to_empty_and_sends() {
    assert_eq!(plain("\n", false, &defaults()), sent(""));
}

#[test]
fn trim_off_keeps_the_break_and_asks() {
    let mut s = defaults();
    s.trim_final_line_break = false;
    assert_eq!(
        plain("ls\n", false, &s),
        asked("ls\n", vec![PasteReason::Lines(2)])
    );
}

#[test]
fn reasons_check_the_text_as_held_without_trimming() {
    // `check` trims this to `ls` and sends it; the re-check of a held text trims nothing.
    assert_eq!(
        reasons("ls\n", PasteKind::Plain, false, &defaults()),
        [PasteReason::Lines(2)]
    );
    assert_eq!(reasons("ls\n", PasteKind::Plain, true, &defaults()), []);
    assert_eq!(
        reasons("\x1b", PasteKind::Raw, true, &defaults()),
        [controls(1, &["ESC"], false)]
    );
}

#[test]
fn two_lines_bracketed_off_asks() {
    assert_eq!(
        plain("a\nb", false, &defaults()),
        asked("a\nb", vec![PasteReason::Lines(2)])
    );
}

#[test]
fn two_lines_bracketed_on_sends() {
    assert_eq!(plain("a\nb", true, &defaults()), sent("a\nb"));
}

#[test]
fn a_final_break_after_other_breaks_is_not_trimmed() {
    assert_eq!(
        plain("a\nb\n", false, &defaults()),
        asked("a\nb\n", vec![PasteReason::Lines(3)])
    );
}

#[test]
fn crlf_counts_as_one_break() {
    assert_eq!(
        plain("a\r\nb", false, &defaults()),
        asked("a\r\nb", vec![PasteReason::Lines(2)])
    );
}

#[test]
fn confirm_line_breaks_off_sends() {
    let mut s = defaults();
    s.confirm_line_breaks = false;
    assert_eq!(plain("a\nb", false, &s), sent("a\nb"));
}

#[test]
fn large_asks_even_when_bracketed() {
    let over = "x".repeat(64 * 1024 + 1);
    assert_eq!(
        plain(&over, true, &defaults()),
        asked(&over, vec![PasteReason::Large(65537)])
    );
    let exact = "x".repeat(64 * 1024);
    assert_eq!(plain(&exact, true, &defaults()), sent(&exact));
    let mut off = defaults();
    off.confirm_over_kib = 0;
    assert_eq!(plain(&over, true, &off), sent(&over));
}

#[test]
fn raw_with_controls_always_asks() {
    assert_eq!(
        raw("a\x1b[1m\x03\x1b", true, &quiet()),
        asked(
            "a\x1b[1m\x03\x1b",
            vec![controls(3, &["ESC", "Ctrl+C"], false)]
        )
    );
}

#[test]
fn raw_is_not_trimmed() {
    assert_eq!(raw("ls\n", true, &defaults()), sent("ls\n"));
}

#[test]
fn raw_without_controls_follows_the_ordinary_checks() {
    assert_eq!(
        raw("a\nb", false, &defaults()),
        asked("a\nb", vec![PasteReason::Lines(2)])
    );
}

#[test]
fn ordinary_paste_never_asks_about_controls() {
    assert_eq!(plain("a\x1bb", true, &defaults()), sent("a\x1bb"));
}

#[test]
fn raw_names_at_most_five_then_more() {
    let text = "\x00\x01\x02\x03\x04\x05";
    assert_eq!(
        raw(text, true, &quiet()),
        asked(
            text,
            vec![controls(
                6,
                &["NUL", "Ctrl+A", "Ctrl+B", "Ctrl+C", "Ctrl+D"],
                true
            )]
        )
    );
}

#[test]
fn control_names() {
    let name = |c: char| {
        let text = c.to_string();
        match raw(&text, true, &quiet()) {
            PasteCheck::Ask { reasons, .. } => match &reasons[0] {
                PasteReason::Controls { count, names, .. } => {
                    assert_eq!(*count, 1);
                    names[0]
                }
                other => panic!("{other:?}"),
            },
            PasteCheck::Send(_) => "",
        }
    };
    assert_eq!(name('\u{0}'), "NUL");
    assert_eq!(name('\u{1}'), "Ctrl+A");
    assert_eq!(name('\u{1a}'), "Ctrl+Z");
    assert_eq!(name('\u{1b}'), "ESC");
    assert_eq!(name('\u{1c}'), "Ctrl+\\");
    assert_eq!(name('\u{1d}'), "Ctrl+]");
    assert_eq!(name('\u{1e}'), "Ctrl+^");
    assert_eq!(name('\u{1f}'), "Ctrl+_");
    assert_eq!(name('\u{7f}'), "DEL");
    assert_eq!(name('\u{80}'), "U+0080");
    assert_eq!(name('\u{9b}'), "U+009B");
    assert_eq!(name('\u{9f}'), "U+009F");
    for c in ['\t', '\r', '\n', 'a', '\u{a0}'] {
        assert_eq!(name(c), "", "{c:?}");
    }
}

#[test]
fn reasons_combine_in_order() {
    let mut text = "a\n\x1b".to_string();
    text.push_str(&"x".repeat(2 * 1024));
    let mut s = defaults();
    s.confirm_over_kib = 1;
    let PasteCheck::Ask { reasons, .. } = raw(&text, false, &s) else {
        panic!("expected a dialog");
    };
    assert_eq!(
        reasons,
        vec![
            PasteReason::Lines(2),
            PasteReason::Large(text.len()),
            controls(1, &["ESC"], false)
        ]
    );
}

#[test]
fn over_max_paste_is_refused() {
    let big = "x".repeat(MAX_PASTE + 1);
    assert!(matches!(
        check(&big, PasteKind::Plain, true, &defaults()),
        Err(PasteError::TooLarge { .. })
    ));
}

#[test]
fn reason_lines() {
    assert_eq!(
        reason_line(&PasteReason::Lines(12)),
        "12 lines, and the program has not turned on bracketed paste: each line may run as a command."
    );
    assert_eq!(reason_line(&PasteReason::Large(240 * 1024)), "240 KiB.");
    assert_eq!(reason_line(&PasteReason::Large(1025)), "2 KiB.");
    assert_eq!(
        reason_line(&controls(3, &["ESC", "Ctrl+C"], false)),
        "3 control characters (ESC, Ctrl+C), sent as typed."
    );
    assert_eq!(
        reason_line(&controls(9, &["ESC", "Ctrl+C"], true)),
        "9 control characters (ESC, Ctrl+C, …), sent as typed."
    );
    assert_eq!(
        reason_line(&controls(1, &["ESC"], false)),
        "1 control character (ESC), sent as typed."
    );
}

#[test]
fn preview_shows_controls() {
    assert_eq!(preview("a\x1b[1mb\r\nc\td\u{9b}"), "a^[[1mb\nc\td<U+009B>");
    assert_eq!(preview("a\rb\nc"), "a\nb\nc");
}

#[test]
fn preview_cuts_at_200_lines() {
    let text = (0..250)
        .map(|i| format!("l{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let want = (0..200)
        .map(|i| format!("l{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(preview(&text), format!("{want}\n… 50 more lines"));
}

#[test]
fn preview_closing_line_counts_one_line_in_the_singular() {
    let lines = (0..201).map(|i| format!("l{i}")).collect::<Vec<_>>();
    let want = lines[..200].join("\n");
    assert_eq!(preview(&lines.join("\n")), format!("{want}\n… 1 more line"));
}

#[test]
fn preview_of_200_lines_and_a_final_break_has_no_closing_line() {
    let lines = (0..200).map(|i| format!("l{i}")).collect::<Vec<_>>();
    let want = lines.join("\n");
    assert_eq!(preview(&format!("{want}\n")), want);
    assert_eq!(preview(&format!("{want}\r\n")), want);
}

#[test]
fn preview_cuts_at_16_kib_mid_line() {
    let text = "x".repeat(40 * 1024);
    assert_eq!(
        preview(&text),
        format!("{}\n… 24 more KiB", "x".repeat(16 * 1024))
    );
}

#[test]
fn preview_of_a_short_text_is_whole() {
    let text = (0..200)
        .map(|i| format!("l{i}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(preview(&text), text);
}

#[test]
fn rerun_visible_controls_unchanged() {
    assert_eq!(visible_controls("a\x1b\t\n\x7f\u{9b}"), "a^[\t\n^?\u{9b}");
}
