//! Quick select uses displayed cells, including soft wraps and OSC 8 spans.
use witty_term::{EventBatch, TermState};

fn term(cols: u16, rows: u16, text: &str) -> TermState {
    let mut t = TermState::new(cols, rows, 50);
    t.feed(
        text.as_bytes(),
        std::time::Instant::now(),
        &mut EventBatch::new(),
    );
    t
}

#[test]
fn wrapped_path_keeps_wide_and_combining_characters() {
    let t = term(6, 4, "a\u{301} src/別 2abcdef");
    let found = t.quick_select_row(0, 10);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].range.start.offset, 2);
    assert_eq!(found[0].range.end.offset, 7);
    assert!(found[0].link);
    let second = t.quick_select_row(1, 10);
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].range.start.offset, 9);
    assert!(!second[0].link);
    assert_eq!(t.quick_select_row(2, 10), []);
}

#[test]
fn explicit_links_win_and_wrapped_labels_get_one_hint() {
    let t = term(
        6,
        4,
        "\x1b]8;;https://example.org\x07x.rs y.rs\x1b]8;;\x07 z.rs",
    );
    let found = t.quick_select_row(0, 10);
    assert_eq!(found.len(), 1);
    assert!(found[0].link);
    assert_eq!(found[0].range.end.offset, 8);
    let next = t.quick_select_row(1, 10);
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].range.start.offset, 10);
}

#[test]
fn no_partial_tokens_at_viewport_edges_and_limit_applies_in_order() {
    let t = term(8, 2, "old/path/abc.rs x.rs");
    assert_eq!(t.quick_select_row(0, 1), []);
    assert_eq!(t.quick_select_row(1, 1).len(), 1);
    let t = term(18, 2, "192.0.2.1 a.rs b.c");
    assert_eq!(t.quick_select_row(0, 0), []);
    let found = t.quick_select_row(0, 2);
    assert_eq!(found.len(), 2);
    assert!(!found[0].link);
    assert!(found[1].link);
    assert_eq!(t.quick_select_row(2, 2), []);
}

#[test]
fn a_clipped_url_cannot_expose_an_embedded_filename() {
    let t = term(10, 2, "https://a/word[x.rs] good.rs");
    let first = t.quick_select_row(0, 10);
    assert!(first.is_empty(), "{first:?}");
    assert_eq!(t.quick_select_row(1, 10).len(), 1);
}

#[test]
fn custom_patterns_copy_wrapped_text_and_keep_built_in_links_in_charge() {
    let mut patterns = witty_core::QuickPatterns::compile(&["TASK-[0-9]+", "https://[a-z.]+"])
        .expect("valid patterns");
    let t = term(12, 4, "x TASK-123456 https://a.com");
    let first = t.quick_select_with(0, 10, Some(&mut patterns));
    assert_eq!(first.len(), 1);
    assert!(!first[0].link);
    assert_eq!(
        (first[0].range.start.offset, first[0].range.end.offset),
        (2, 12)
    );
    let second = t.quick_select_with(1, 10, Some(&mut patterns));
    assert_eq!(second.len(), 1);
    assert!(second[0].link);
    let t = term(32, 2, "\x1b]8;;https://a.org\x07TASK-5\x1b]8;;\x07 TASK-6");
    let matches = t.quick_select_with(0, 10, Some(&mut patterns));
    assert_eq!(matches.len(), 2);
    assert!(matches[0].link);
    assert!(!matches[1].link);
}
