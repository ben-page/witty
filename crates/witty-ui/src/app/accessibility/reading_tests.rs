//! What a screen reader is told as a terminal's text changes: the trees of successive frames, compared as
//! AccessKit's AT-SPI adapter compares them (one removal and one insertion for each tree that differs).

use std::collections::HashMap;

use egui::accesskit::{Live, Node, NodeId, Role, TreeUpdate};
use witty_platform::conformance::allocations;
use witty_protocol::{CursorView, Pos, ScreenView};

use super::super::ClientApp;
use super::super::test_support::{FrameIn, tabs, term, term_view};
use crate::paste_check::PasteKind;
use crate::test_frame::{isolated, settled_costs};

const COLS: u16 = 20;
const TICK: f64 = 1.0 / 60.0;

/// A row: the line it belongs to, where in the line it starts, and its text.
type RowOf<'a> = (u64, u32, &'a str);

/// What a reader was told, and what it can read now.
#[derive(Default)]
struct Reader {
    /// The terminal's text, `None` while it has none to offer.
    text: Option<String>,
    removed: Vec<String>,
    inserted: Vec<String>,
    /// Whether each insertion ended at the caret when it was sent.
    at_caret: Vec<bool>,
    announced: Vec<String>,
    /// Trees whose terminal differed from the last.
    changes: usize,
}

impl Reader {
    /// Takes a tree as `emit_text_change_if_needed_parent` of `accesskit_atspi_common` 0.21 does.
    fn take(&mut self, tree: &TreeUpdate) {
        let (text, caret) = document(tree);
        self.changes += usize::from(text != self.text);
        if let (Some(old), Some(new)) = (&self.text, &text)
            && old != new
        {
            let start = old
                .chars()
                .zip(new.chars())
                .take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum::<usize>();
            let end = old[start..]
                .chars()
                .rev()
                .zip(new[start..].chars().rev())
                .take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum::<usize>();
            let gone = &old[start..old.len() - end];
            let come = &new[start..new.len() - end];
            if !gone.is_empty() {
                self.removed.push(gone.to_owned());
            }
            if !come.is_empty() {
                self.inserted.push(come.to_owned());
                self.at_caret.push(caret == Some(new.len() - end));
            }
        }
        self.text = text;
        self.announced.extend(
            tree.nodes
                .iter()
                .filter(|(_, n)| n.live() == Some(Live::Polite))
                .filter_map(|(_, n)| n.label().map(str::to_owned)),
        );
    }

    /// Forgets what was told, not what can be read.
    fn hush(&mut self) {
        let text = self.text.take();
        *self = Self {
            text,
            ..Self::default()
        };
    }
}

/// The terminal's text and the caret's place in it. Checks that the runs on one line name each other, as the
/// adapter follows those names without checking them.
fn document(tree: &TreeUpdate) -> (Option<String>, Option<usize>) {
    let nodes: HashMap<NodeId, &Node> = tree.nodes.iter().map(|(id, n)| (*id, n)).collect();
    let (_, terminal) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Terminal)
        .expect("a focused terminal");
    let focus = terminal.text_selection().map(|s| s.focus);
    let (mut text, mut caret) = (String::new(), None);
    let runs = terminal.children();
    for (i, id) in runs.iter().enumerate() {
        let run = nodes[id];
        assert_eq!(run.role(), Role::TextRun);
        let value = run.value().unwrap();
        let lengths = run.character_lengths();
        assert_eq!(
            lengths.iter().map(|n| usize::from(*n)).sum::<usize>(),
            value.len()
        );
        if let Some(next) = run.next_on_line() {
            assert_eq!(Some(&next), runs.get(i + 1));
            assert_eq!(nodes[&next].previous_on_line(), Some(*id));
            assert!(!value.ends_with('\n'));
        }
        if let Some(before) = run.previous_on_line() {
            assert_eq!(nodes[&before].next_on_line(), Some(*id));
        }
        if let Some(focus) = focus.filter(|f| f.node == *id) {
            let before = lengths[..focus.character_index].iter();
            caret = Some(text.len() + before.map(|n| usize::from(*n)).sum::<usize>());
        }
        text.push_str(value);
    }
    if runs.is_empty() {
        (None, None)
    } else {
        (Some(text), caret)
    }
}

struct Desk {
    app: ClientApp,
    reader: Reader,
}

impl Desk {
    fn new(rows: &[RowOf<'_>], caret: Option<(u16, u16)>) -> Self {
        let mut app = ClientApp::for_test();
        app.ctx.enable_accesskit();
        app.show(tabs(&[(1, 1)], 0));
        let mut desk = Self {
            app,
            reader: Reader::default(),
        };
        desk.put(rows, caret);
        desk.app.settle();
        desk.rest();
        desk.reader.hush();
        desk
    }

    /// The server's screen: every row of it, and the caret's row and column.
    fn put(&mut self, rows: &[RowOf<'_>], caret: Option<(u16, u16)>) {
        self.put_at(ScreenView::Primary, 0, rows, caret);
    }

    fn put_at(
        &mut self,
        screen: ScreenView,
        back: u32,
        rows: &[RowOf<'_>],
        caret: Option<(u16, u16)>,
    ) {
        let count = u16::try_from(rows.len()).unwrap();
        let mut view = term_view(COLS, count, 100, back);
        for (row, (line, offset, text)) in (0..).zip(rows) {
            view.row_starts[usize::from(row)] = Pos::new(screen, *line, *offset);
            for (cell, c) in view.grid.row_mut(row).iter_mut().zip(text.chars()) {
                cell.text = c.to_string();
            }
        }
        if let Some((row, col)) = caret {
            view.program_cursor = CursorView {
                visible: true,
                row,
                col,
                ..CursorView::default()
            };
            view.grid.cursor = view.program_cursor;
        }
        self.app.add_term(term(1), view);
    }

    fn frame(&mut self) {
        let out = self.app.frame(FrameIn::idle().after(TICK));
        let tree = out.platform_output.accesskit_update.expect("enabled");
        self.reader.take(&tree);
    }

    /// Two seconds of frames with nothing new.
    fn rest(&mut self) {
        for _ in 0..120 {
            self.frame();
        }
    }
}

#[test]
fn a_new_line_on_a_full_screen_takes_one_off_the_top_and_adds_one_below() {
    let mut desk = Desk::new(
        &[(1, 0, "one"), (2, 0, "two"), (3, 0, "three"), (4, 0, "$ ")],
        Some((3, 2)),
    );
    desk.put(
        &[(2, 0, "two"), (3, 0, "three"), (4, 0, "$ "), (5, 0, "$ ")],
        Some((3, 2)),
    );
    desk.rest();
    assert_eq!(desk.reader.removed, ["one\n"]);
    assert_eq!(desk.reader.inserted, ["\n$ "]);
    assert_eq!(desk.reader.text.as_deref(), Some("two\nthree\n$ \n$ "));
    assert_eq!(desk.reader.at_caret, [true]);
}

#[test]
fn a_command_and_its_output_are_inserted_together_below_a_full_screen() {
    let mut desk = Desk::new(
        &[(1, 0, "one"), (2, 0, "two"), (3, 0, "three"), (4, 0, "$ ")],
        Some((3, 2)),
    );
    // The command line is finished in the same update that scrolls.
    desk.put(
        &[
            (3, 0, "three"),
            (4, 0, "$ make"),
            (5, 0, "done"),
            (6, 0, "$ "),
        ],
        Some((3, 2)),
    );
    desk.rest();
    assert_eq!(desk.reader.removed, ["one\ntwo\n"]);
    assert_eq!(desk.reader.inserted, ["make\ndone\n$ "]);
}

#[test]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // test: a count of lines
fn steady_output_is_inserted_once_line_by_line() {
    let name = |n: u64| format!("line {n}");
    let mut desk = Desk::new(
        &[(0, 0, "line 0"), (1, 0, ""), (2, 0, ""), (3, 0, "")],
        None,
    );
    // 50 lines a second for two seconds.
    let (mut shown, mut clock) = (0, 0.0);
    while shown < 100 {
        clock += TICK;
        let due = ((clock * 50.0) as u64).min(100);
        if due != shown {
            shown = due;
            let first = shown.saturating_sub(9);
            let names: Vec<_> = (first..first + 10)
                .map(|n| if n <= shown { name(n) } else { String::new() })
                .collect();
            let rows: Vec<_> = (first..)
                .zip(&names)
                .map(|(n, t)| (n, 0, t.as_str()))
                .collect();
            // The screen has ten rows from the first.
            desk.put(&rows, None);
        }
        desk.frame();
    }
    desk.rest();
    let heard = desk.reader.inserted.concat();
    let heard: Vec<_> = heard.split_whitespace().collect();
    let wanted: Vec<_> = (1..=100)
        .flat_map(|n| ["line".to_owned(), n.to_string()])
        .collect();
    assert_eq!(heard, wanted);
}

#[test]
fn reading_the_history_inserts_nothing_and_coming_back_only_what_is_new() {
    let live = [(7, 0, "seven"), (8, 0, "eight"), (9, 0, "$ ")];
    let mut desk = Desk::new(&live, Some((2, 2)));
    for top in [4, 1, 3] {
        let rows = [
            (top, 0, "older"),
            (top + 1, 0, "old"),
            (top + 2, 0, "not new"),
        ];
        desk.put_at(
            ScreenView::Primary,
            u32::try_from(9 - top).unwrap(),
            &rows,
            None,
        );
        desk.rest();
        assert_eq!(desk.reader.text.as_deref(), Some("older\nold\nnot new"));
    }
    desk.put(&live, Some((2, 2)));
    desk.rest();
    assert_eq!(desk.reader.inserted, [] as [&str; 0]);
    assert_eq!(desk.reader.text.as_deref(), Some("seven\neight\n$ "));

    desk.put_at(
        ScreenView::Primary,
        3,
        &[(4, 0, "older"), (5, 0, "old"), (6, 0, "six")],
        None,
    );
    desk.rest();
    desk.put(&[(8, 0, "eight"), (9, 0, "$ "), (10, 0, "fresh")], None);
    desk.rest();
    assert_eq!(desk.reader.inserted, ["\nfresh"]);
    assert_eq!(desk.reader.text.as_deref(), Some("eight\n$ \nfresh"));
}

#[test]
fn history_passed_in_quick_steps_inserts_nothing() {
    let mut desk = Desk::new(&[(50, 0, "live"), (51, 0, "$ ")], Some((1, 2)));
    for top in (20..49).rev() {
        let (a, b) = (format!("row {top}"), format!("row {}", top + 1));
        desk.put_at(
            ScreenView::Primary,
            50,
            &[(top, 0, &a), (top + 1, 0, &b)],
            None,
        );
        desk.frame();
    }
    desk.rest();
    assert_eq!(desk.reader.inserted, [] as [&str; 0]);
    assert_eq!(desk.reader.text.as_deref(), Some("row 20\nrow 21"));
}

#[test]
fn a_taller_screen_does_not_read_the_history_it_uncovers() {
    let mut desk = Desk::new(&[(8, 0, "eight"), (9, 0, "$ ")], Some((1, 2)));
    desk.put(
        &[
            (6, 0, "six"),
            (7, 0, "seven"),
            (8, 0, "eight"),
            (9, 0, "$ "),
            (10, 0, "late"),
        ],
        None,
    );
    desk.rest();
    assert_eq!(desk.reader.inserted, ["\nlate"]);
    assert_eq!(
        desk.reader.text.as_deref(),
        Some("six\nseven\neight\n$\nlate")
    );
}

#[test]
fn a_scroll_inside_a_program_reads_only_the_row_it_brings() {
    let rows = |body: [&'static str; 3]| {
        [
            (0, 0, "title"),
            (1, 0, body[0]),
            (2, 0, body[1]),
            (3, 0, body[2]),
            (4, 0, "status"),
        ]
    };
    let alternate = ScreenView::Alternate;
    let mut desk = Desk::new(&[(0, 0, "")], None);
    desk.put_at(alternate, 0, &rows(["a", "b", "c"]), None);
    desk.rest();
    desk.reader.hush();
    desk.put_at(alternate, 0, &rows(["b", "c", "d"]), None);
    desk.rest();
    assert_eq!(desk.reader.removed, ["a\n"]);
    assert_eq!(desk.reader.inserted, ["d\n"]);
    desk.reader.hush();
    desk.put_at(alternate, 0, &rows(["a", "b", "c"]), None);
    desk.rest();
    assert_eq!(desk.reader.removed, ["d\n"]);
    assert_eq!(desk.reader.inserted, ["a\n"]);
}

#[test]
fn a_flood_changes_the_tree_a_few_times_a_second() {
    let mut desk = Desk::new(&[(0, 0, "$ "), (1, 0, "")], Some((0, 2)));
    let mut line = 1;
    let mut flood = |desk: &mut Desk, frames: usize| {
        desk.reader.hush();
        for _ in 0..frames {
            line += 3000;
            let (a, b) = (line.to_string(), (line + 1).to_string());
            desk.put(&[(line, 0, &a), (line + 1, 0, &b)], None);
            desk.frame();
        }
        desk.reader.changes
    };
    let (first, later) = (flood(&mut desk, 60), flood(&mut desk, 120));
    assert!(first <= 6, "{first} trees in the first second");
    assert!(later <= 5, "{later} trees in the next two seconds");
    desk.rest();
    assert_eq!(desk.reader.text, Some(format!("{line}\n{}", line + 1)));
}

#[test]
fn a_wrapped_line_is_one_line_with_whole_words() {
    let desk = Desk::new(
        &[
            (1, 0, "item1 item2 and item"),
            (1, 20, "24 is the last one. "),
            (1, 40, "Then more"),
            (2, 0, "$ "),
        ],
        Some((3, 2)),
    );
    assert_eq!(
        desk.reader.text.as_deref(),
        Some("item1 item2 and item24 is the last one. Then more\n$ ")
    );
    let mut app = desk.app;
    let out = app.frame(FrameIn::idle().after(TICK));
    let tree = out.platform_output.accesskit_update.unwrap();
    let nodes: HashMap<NodeId, &Node> = tree.nodes.iter().map(|(id, n)| (*id, n)).collect();
    let (_, terminal) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Terminal)
        .unwrap();
    let runs: Vec<_> = terminal.children().iter().map(|id| nodes[id]).collect();
    assert_eq!(runs.len(), 4);
    let linked = |n: &Node| (n.previous_on_line().is_some(), n.next_on_line().is_some());
    assert_eq!(
        runs.iter().map(|n| linked(n)).collect::<Vec<_>>(),
        [(false, true), (true, true), (true, false), (false, false)]
    );
    // "24" goes on with the word above; "Then" starts one.
    assert_eq!(runs[1].word_starts().first(), Some(&3));
    assert_eq!(runs[2].word_starts().first(), Some(&0));
}

#[test]
fn rows_below_the_last_text_and_the_caret_are_not_read() {
    let mut desk = Desk::new(
        &[(1, 0, "$ "), (2, 0, ""), (3, 0, ""), (4, 0, "")],
        Some((0, 2)),
    );
    assert_eq!(desk.reader.text.as_deref(), Some("$ "));
    desk.put(
        &[(1, 0, "$ x"), (2, 0, "red"), (3, 0, ""), (4, 0, "")],
        Some((2, 0)),
    );
    desk.rest();
    assert_eq!(desk.reader.text.as_deref(), Some("$ x\nred\n"));
    assert_eq!(desk.reader.at_caret, [true]);
}

#[test]
fn an_announcement_joins_wrapped_rows() {
    let mut desk = Desk::new(&[(1, 0, "$ "), (2, 0, ""), (2, 20, ""), (3, 0, "")], None);
    desk.app.reader_reads_terminals(false);
    desk.put(
        &[
            (1, 0, "$ "),
            (2, 0, "item1 item2 and item"),
            (2, 20, "24"),
            (3, 0, "end"),
        ],
        None,
    );
    desk.rest();
    assert_eq!(desk.reader.announced, ["item1 item2 and item24\nend"]);
}

#[test]
fn output_that_ends_at_the_caret_is_announced_only_where_the_reader_needs_it() {
    for (reads, announced) in [(true, 0), (false, 1)] {
        let mut desk = Desk::new(&[(1, 0, "$ "), (2, 0, ""), (3, 0, "")], Some((0, 2)));
        desk.app.reader_reads_terminals(reads);
        desk.put(
            &[(1, 0, "$ x"), (2, 0, "ready"), (3, 0, "$ ")],
            Some((2, 2)),
        );
        desk.rest();
        assert_eq!(desk.reader.inserted, ["x\nready\n$ "]);
        assert_eq!(desk.reader.announced.len(), announced, "{reads}");
    }
}

#[test]
fn output_after_a_paste_is_announced_until_a_key_is_pressed() {
    let mut desk = Desk::new(&[(1, 0, "$ "), (2, 0, ""), (3, 0, "")], Some((0, 2)));
    desk.app.reader_reads_terminals(true);
    desk.app.paste_to(term(1), "date", PasteKind::Plain);
    desk.put(
        &[(1, 0, "$ date"), (2, 0, "noon"), (3, 0, "$ ")],
        Some((2, 2)),
    );
    desk.rest();
    assert_eq!(desk.reader.announced, ["date\nnoon\n$"]);
    let key = FrameIn::new(vec![crate::test_events::press(egui::Key::A)]);
    desk.app.frame(key.after(TICK));
    desk.put(
        &[(1, 0, "$ date"), (2, 0, "noon"), (3, 0, "$ a")],
        Some((2, 3)),
    );
    desk.rest();
    assert_eq!(desk.reader.announced.len(), 1);
}

#[test]
fn output_away_from_the_caret_is_always_announced() {
    let mut desk = Desk::new(&[(1, 0, ""), (2, 0, "> "), (3, 0, "keys")], Some((1, 2)));
    desk.app.reader_reads_terminals(true);
    desk.put(
        &[(1, 0, "thinking"), (2, 0, "> "), (3, 0, "keys")],
        Some((1, 2)),
    );
    desk.frame();
    // Output at the caret within the pause doesn't drop what was still to be said.
    desk.put(
        &[(1, 0, "thinking"), (2, 0, "> yes"), (3, 0, "keys")],
        Some((1, 5)),
    );
    desk.rest();
    assert_eq!(desk.reader.announced, ["thinking"]);
    desk.put(
        &[(1, 0, "almost"), (2, 0, "> yes"), (3, 0, "keys")],
        Some((1, 5)),
    );
    desk.frame();
    desk.put(
        &[(1, 0, "finished"), (2, 0, "> yes"), (3, 0, "keys")],
        Some((1, 5)),
    );
    desk.frame();
    desk.put(
        &[(1, 0, "finished"), (2, 0, "> yes!"), (3, 0, "keys")],
        Some((1, 6)),
    );
    desk.rest();
    assert_eq!(desk.reader.announced, ["thinking", "almost", "finished\n!"]);
}

#[test]
fn without_a_reader_the_text_costs_nothing() {
    isolated(|| {
        let cost = |cols, rows| {
            let mut app = ClientApp::for_test();
            app.show(tabs(&[(1, 1)], 0));
            app.add_term(term(1), term_view(cols, rows, 0, 0));
            for _ in 0..10 {
                app.frame(FrameIn::idle().after(TICK));
            }
            let mut turn = 0_u32;
            let [cost] = settled_costs(|| {
                turn += 1;
                let view = app.mirror.term_mut(term(1)).unwrap();
                let text = if turn.is_multiple_of(2) { "x" } else { "y" };
                for cell in view.grid.row_mut(0) {
                    cell.text = text.into();
                }
                [allocations(|| app.frame(FrameIn::idle().after(TICK))).1]
            });
            cost
        };
        assert_eq!(cost(2, 1), cost(140, 45));
    });
}
