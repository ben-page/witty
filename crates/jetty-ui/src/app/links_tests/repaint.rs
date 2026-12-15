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
