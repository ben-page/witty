//! Tests for the menu tree: chord letters and their labels.

use super::*;

fn letters(entries: &[Entry]) -> Vec<Option<char>> {
    entries.iter().map(|e| e.letter).collect()
}

fn cmd(label: &str) -> Entry {
    Entry::command(label, Command::NewTab)
}

#[test]
fn explicit_letters_win_and_autos_fill_gaps() {
    let mut e = vec![cmd("New Tab").key('n'), cmd("New Window"), cmd("Notes")];
    assign_letters(&mut e);
    assert_eq!(letters(&e), [Some('n'), Some('w'), Some('o')]);

    // An explicit key claims its letter before any auto entry, even a
    // later one: "Copy" cannot take `c`, so it takes `o`.
    let mut e = vec![cmd("Copy"), cmd("Close").key('c'), cmd("Open")];
    assign_letters(&mut e);
    assert_eq!(letters(&e), [Some('o'), Some('c'), Some('p')]);

    // Explicit keys are lowercased; word starts are tried in order.
    let mut e = vec![
        cmd("Split Right").key('S'),
        cmd("Split Down"),
        cmd("Select All"),
    ];
    assign_letters(&mut e);
    assert_eq!(letters(&e), [Some('s'), Some('d'), Some('a')]);
}

#[test]
fn letters_fall_back_to_any_letter_then_digits() {
    // "ab" takes its word start a, "ba" its word start b. "Ab" and "BA"
    // find every letter taken and take digits; "…" has no letter at all.
    let mut e = vec![cmd("ab"), cmd("ba"), cmd("Ab"), cmd("BA"), cmd("…")];
    assign_letters(&mut e);
    assert_eq!(
        letters(&e),
        [Some('a'), Some('b'), Some('1'), Some('2'), Some('3')]
    );
}

#[test]
fn a_level_can_run_out_of_letters() {
    let mut e: Vec<Entry> = (0..37).map(|_| cmd("x")).collect();
    assign_letters(&mut e);
    assert_eq!(e[0].letter, Some('x'));
    assert_eq!(e[1].letter, Some('1'));
    assert_eq!(e[9].letter, Some('9'));
    assert_eq!(e[10].letter, Some('0'));
    // Only 11 distinct characters are reachable from "x".
    assert_eq!(e[11].letter, None);
    assert_eq!(e[36].letter, None);
}

#[test]
fn repeated_explicit_key_falls_back_to_auto() {
    let mut e = vec![cmd("Move Left").key('h'), cmd("Hide").key('h')];
    assign_letters(&mut e);
    // "Hide": h is taken, no other word, so its next free letter, i.
    assert_eq!(letters(&e), [Some('h'), Some('i')]);
}

#[test]
fn explicit_key_that_is_not_a_letter_or_digit_falls_back_to_auto() {
    let mut e = vec![cmd("Paste").key('+')];
    assign_letters(&mut e);
    assert_eq!(letters(&e), [Some('p')]);
}

#[test]
fn assignment_is_deterministic() {
    let build = || {
        vec![
            cmd("New Tab"),
            cmd("Move Tab Left").key('h'),
            cmd("Rename Tab…"),
            Entry::separator(),
            cmd("Recently Closed"),
        ]
    };
    let mut a = build();
    let mut b = build();
    assign_letters(&mut a);
    assign_letters(&mut b);
    assert_eq!(a, b);

    // Appending an entry (even one with a clashing explicit key) never
    // changes an earlier entry with an explicit key.
    let mut c = build();
    c.push(cmd("Hello").key('h'));
    c.push(cmd("Anything"));
    assign_letters(&mut c);
    assert_eq!(c[1].letter, Some('h'));
    assert_eq!(c[5].letter, Some('e'));
}

#[test]
fn separators_and_notes_get_no_letter() {
    let mut e = vec![
        Entry::note("Nothing closed yet"),
        Entry::separator(),
        cmd("New Tab"),
    ];
    assign_letters(&mut e);
    // The note does not hold `n` back from New Tab.
    assert_eq!(letters(&e), [None, None, Some('n')]);
}

#[test]
fn submenus_are_lettered_independently() {
    let mut e = vec![
        cmd("Wrap"),
        Entry::submenu(
            "Tab Style",
            vec![
                Entry::radio("Wrap", Command::NewTab, true),
                Entry::radio("Scroll", Command::NewTab, false),
            ],
        ),
    ];
    assign_letters(&mut e);
    assert_eq!(letters(&e), [Some('w'), Some('t')]);
    let EntryKind::Submenu(sub) = &e[1].kind else {
        panic!("not a submenu");
    };
    // `w` is taken in the parent but free in the submenu.
    assert_eq!(letters(sub), [Some('w'), Some('s')]);
}

#[test]
fn list_key_runs_digits_then_letters() {
    assert_eq!(list_key(0), Some('1'));
    assert_eq!(list_key(8), Some('9'));
    assert_eq!(list_key(9), Some('0'));
    assert_eq!(list_key(10), Some('a'));
    assert_eq!(list_key(35), Some('z'));
    assert_eq!(list_key(36), None);
    assert_eq!(list_key(usize::MAX), None);
}

#[test]
fn letter_span_prefers_word_starts() {
    assert_eq!(letter_span("Close Other Tabs", 'o'), Some(6..7));
    assert_eq!(letter_span("Resize Panes", 'e'), Some(1..2));
    assert_eq!(letter_span("New Tab", 'n'), Some(0..1));
    assert_eq!(letter_span("Command Palette…", 'p'), Some(8..9));
    assert_eq!(letter_span(">_  Shell", '1'), None);
    // Byte offsets, not char offsets.
    assert_eq!(letter_span("é x", 'x'), Some(3..4));
}
