//! What a repaint keeps: a hover, a file link waiting on the worker and a pending request survive an
//! update that redraws their rows with the same text (`watch`, a full-screen program, #264), and are
//! dropped by a change in their own cells, wherever those are on screen (#260).

use super::*;

/// Row 2 of [`armed_on_url`]'s terminal: a URL over columns 4..=22.
const ROW: &str = "see https://a.example/x now";

/// Terminal 1 with row 2 showing [`ROW`], the pointer at (10, 2) hovering its URL, Ctrl held.
fn armed_on_url() -> ClientApp {
    let mut app = app();
    write_rows(&mut app, &[(2, ROW)]);
    hovering_url(&mut app, 10, 2, 4, 22);
    app.hover_with(next(&app), at(&app, 10, 2), Modifiers::CTRL);
    assert!(app.links.hover().is_some_and(|h| h.armed), "armed");
    assert_eq!(requests(&app), []);
    app
}

/// `app` takes update `u`.
fn take(app: &mut ClientApp, u: ServerMsg) {
    app.inbox.push(u);
    app.drain();
}

/// `text` with the char at column `col` replaced by `X`.
fn one_char_changed(text: &str, col: usize) -> String {
    text.chars()
        .enumerate()
        .map(|(i, c)| if i == col { 'X' } else { c })
        .collect()
}

#[test]
fn a_same_text_repaint_keeps_the_hover() {
    let mut app = armed_on_url();
    let generation = app.links.generation();
    let same = update(&app, &[(2, ROW)], 0);
    take(&mut app, same);
    assert!(
        app.links.hover().is_some_and(|h| h.armed),
        "kept, still armed"
    );
    assert_eq!(
        app.links.generation(),
        generation,
        "the pill is not rebuilt"
    );
    assert_eq!(requests(&app), [], "nothing is asked again");
}

#[test]
fn a_change_beside_the_link_keeps_it() {
    let mut app = armed_on_url();
    // A clock ticking after the link, from column 30 on.
    for tick in ["12:00:01", "12:00:02"] {
        let ticked = update(&app, &[(2, &format!("{ROW}   {tick}"))], 0);
        take(&mut app, ticked);
        assert!(app.links.hover().is_some_and(|h| h.armed), "{tick}: kept");
    }
    assert_eq!(requests(&app), []);
}

#[test]
fn a_change_in_the_links_cells_drops_it() {
    let mut app = armed_on_url();
    let changed = update(&app, &[(2, &one_char_changed(ROW, 10))], 0);
    take(&mut app, changed);
    assert!(app.links.hover().is_none(), "a char of the link changed");
    assert_eq!(grid_link(&mut app), None);
    assert_eq!(
        requests(&app),
        [],
        "nothing is asked until the pointer moves"
    );
    // The pointer's cell was forgotten too: a move within it asks again.
    app.move_to(at(&app, 10, 2) + vec2(1.0, 1.0));
    assert_eq!(one_request(&app).1, p(10, 2));
}

#[test]
fn a_same_text_row_that_moved_drops_it() {
    let mut app = armed_on_url();
    let ServerMsg::TermUpdate(mut u) = update(&app, &[(2, ROW)], 0) else {
        panic!("an update");
    };
    // The rows now start one line further on: row 2 shows line 3, which holds the same text.
    u.row_starts = Some((1..=24).map(|line| p(0, line)).collect());
    take(&mut app, ServerMsg::TermUpdate(u));
    assert!(app.links.hover().is_none(), "the link's line left the row");
    assert_eq!(requests(&app), []);
}

#[test]
fn a_same_text_repaint_keeps_a_pending_request() {
    let mut same = asking_on_url();
    let u = update(&same, &[(2, ROW)], 0);
    take(&mut same, u);
    let (id, _) = one_request(&same);
    answer(&mut same, id, Some(url(2, 4, 22)));
    assert!(same.links.hover().is_some(), "the answer hovers");

    // A pending request compares the pointer's whole row: a change beside the link drops it.
    let mut ticked = asking_on_url();
    let u = update(&ticked, &[(2, &format!("{ROW}   12:00:01"))], 0);
    take(&mut ticked, u);
    let (id, _) = one_request(&ticked);
    answer(&mut ticked, id, Some(url(2, 4, 22)));
    assert!(
        ticked.links.hover().is_none(),
        "asked before its row changed"
    );
    assert_eq!(requests(&ticked), []);
}

/// Terminal 1 with row 2 showing [`ROW`] and the pointer at (10, 2), its request sent but not
/// answered (taken by [`one_request`]).
fn asking_on_url() -> ClientApp {
    let mut app = app();
    write_rows(&mut app, &[(2, ROW)]);
    app.move_to(at(&app, 10, 2));
    app
}

#[test]
fn a_same_text_repaint_keeps_a_waiting_file() {
    let mut app = checking_a_file();
    let same = update(&app, &[(2, CHECKED_ROW)], 0);
    take(&mut app, same);
    app.flush_worker();
    assert!(app.links.hover().is_some(), "the file hovers");
    assert_eq!(requests(&app), []);

    // Its cells decide, not the pointer's row: a change beside it keeps it too.
    let mut app = checking_a_file();
    let ticked = update(&app, &[(2, &format!("{CHECKED_ROW}   12:00:01"))], 0);
    take(&mut app, ticked);
    app.flush_worker();
    assert!(app.links.hover().is_some(), "a change beside it");
}

/// A text file whose name spans two rows in the #260 tests.
const WRAPPED: &str = "/p/wrapped/notes.txt";

/// `text` from column `col` of a row.
fn from_col(col: usize, text: &str) -> String {
    format!("{}{text}", " ".repeat(col))
}

/// Terminal 1 showing `rows`, the pointer at cell `pointer` (`(col, row)`), and the text file `path`
/// answered over `range`, its worker reply ready but not yet applied.
fn checking_over(
    rows: &[(u16, &str)],
    pointer: (u16, u16),
    path: &str,
    range: PosRange,
) -> ClientApp {
    let mut app = app();
    write_rows(&mut app, rows);
    let text = facts(FileKind::Text, "text/plain");
    let files = FakeFiles::with(&[(path, Some(text))]);
    app.link_worker = LinkWorker::inline(files, Arc::new(FakeDesktop::default()));
    app.move_to(at(&app, pointer.0, pointer.1));
    let (id, _) = one_request(&app);
    let link = LinkView::new(vec![range], file_target(path, None));
    answer(&mut app, id, Some(link));
    assert!(app.links.hover().is_none(), "waiting on the worker");
    app
}

/// An update of terminal 1 that redraws no row, its rows starting at line `first` and on.
fn rows_from_line(app: &ClientApp, first: u16) -> ServerMsg {
    let ServerMsg::TermUpdate(mut u) = update(app, &[], 0) else {
        panic!("an update");
    };
    u.row_starts = Some((first..first + u.rows).map(|line| p(0, line)).collect());
    ServerMsg::TermUpdate(u)
}

/// The renderer's cells (`row0`, `col0`) to (`row1`, `col1`).
fn sel(row0: u16, col0: u16, row1: u16, col1: u16) -> SelRange {
    SelRange {
        start: (row0, col0),
        end: (row1, col1),
        block: false,
    }
}

#[test]
fn a_waiting_file_that_wraps_is_dropped_by_a_change_on_its_second_row() {
    // Columns 70..=79 of row 2 and 0..=9 of row 3.
    let first = from_col(70, &WRAPPED[..10]);
    let second = format!("{} and more", &WRAPPED[10..]);
    let waiting = || {
        let rows = [(2, first.as_str()), (3, second.as_str())];
        checking_over(&rows, (72, 2), WRAPPED, PosRange::new(p(70, 2), p(9, 3)))
    };

    // A change on its second row past its cells keeps it: it hovers over both rows.
    let mut app = waiting();
    let beside = update(&app, &[(3, &format!("{} and less", &WRAPPED[10..]))], 0);
    take(&mut app, beside);
    app.flush_worker();
    let hover = app.links.hover().expect("a change beside it keeps it");
    assert_eq!(hover.cells, [sel(2, 70, 3, 9)]);

    // One char of it on its second row: dropped.
    let mut app = waiting();
    let changed = update(&app, &[(3, &one_char_changed(&second, 5))], 0);
    take(&mut app, changed);
    app.flush_worker();
    assert!(app.links.hover().is_none(), "its second row changed");
    assert_eq!(requests(&app), []);
}

#[test]
fn a_waiting_file_partly_off_screen_is_dropped_by_a_change_on_its_visible_part() {
    // Columns 70..=79 of row 23, the grid's last; the rest is on line 24, below it.
    let last = from_col(70, &WRAPPED[..10]);
    let waiting = || {
        checking_over(
            &[(23, &last)],
            (72, 23),
            WRAPPED,
            PosRange::new(p(70, 23), p(9, 24)),
        )
    };

    // A change on its row before it keeps it: its visible part hovers.
    let mut app = waiting();
    let beside = update(&app, &[(23, &one_char_changed(&last, 30))], 0);
    take(&mut app, beside);
    app.flush_worker();
    let hover = app.links.hover().expect("a change beside it keeps it");
    assert_eq!(hover.cells, [sel(23, 70, 23, 79)]);

    // One char of its visible part: dropped.
    let mut app = waiting();
    let changed = update(&app, &[(23, &one_char_changed(&last, 75))], 0);
    take(&mut app, changed);
    app.flush_worker();
    assert!(app.links.hover().is_none(), "its visible part changed");
    assert_eq!(requests(&app), []);

    // Adversarial: the rows move up under a pending request without a row redrawn. The pointer's row
    // now shows another line, so the move drops the request: its answer is ignored and the worker is
    // not asked, both for an answer wholly below the grid and for one that reaches the rows now shown.
    for (reach, range) in [
        ("below the grid", PosRange::new(p(70, 33), p(9, 34))),
        ("reaching row 23", PosRange::new(p(70, 23), p(9, 34))),
    ] {
        let mut below = super::app();
        let text = facts(FileKind::Text, "text/plain");
        let files = FakeFiles::with(&[(WRAPPED, Some(text))]);
        below.link_worker = LinkWorker::inline(files.clone(), Arc::new(FakeDesktop::default()));
        let lower = rows_from_line(&below, 10);
        take(&mut below, lower);
        below.move_to(at(&below, 72, 23));
        let (id, asked) = one_request(&below);
        assert_eq!(asked, p(72, 33));
        let raised = rows_from_line(&below, 0);
        take(&mut below, raised);
        let link = LinkView::new(vec![range], file_target(WRAPPED, None));
        answer(&mut below, id, Some(link));
        below.flush_worker();
        assert_eq!(files.calls(), 0, "{reach}: the worker was not asked");
        assert!(below.links.hover().is_none(), "{reach}");
    }
}
