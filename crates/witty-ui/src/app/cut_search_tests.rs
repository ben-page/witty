//! A search cut at 4,096 bytes says so (#536), through the real `ClientApp`:
//! the search bar on a second line, the Overview in a row above its list, for
//! as long as nothing is deleted.

use egui::{Event, FullOutput, Key, Modifiers, Rect, Shape};
use witty_protocol::{CrashProtectionOffView, MAX_SEARCH_PATTERN, OverviewRequest};

use super::ClientApp;
use super::ime_field_tests::{bar_open, box_open};
use super::overview_look_tests::styled;
use super::overview_tests::witty_view;
use super::test_support::{FrameIn, shapes, term, text};
use crate::overview::{GroupBy, Row};
use crate::search::SEARCH_CUT_NOTICE;
use crate::test_events::{commit, preedit, press, press_with, text as typed};

/// The most a search holds, in `a`s.
fn full() -> String {
    "a".repeat(MAX_SEARCH_PATTERN)
}

fn paste(text: impl Into<String>) -> Event {
    Event::Paste(text.into())
}

/// `app` in the chrome's fonts and style, which the widths are right with.
fn chromed(app: ClientApp) -> ClientApp {
    crate::chrome::install_fonts(&app.ctx);
    styled(app)
}

/// How many times the notice is drawn in `out`.
fn drawn(out: &FullOutput) -> usize {
    shapes(out)
        .into_iter()
        .filter(|s| matches!(s, Shape::Text(t) if t.galley.text() == SEARCH_CUT_NOTICE))
        .count()
}

/// Gives `events` to the window and draws it until it is settled: how many
/// times the notice is then drawn.
fn after(app: &mut ClientApp, events: Vec<Event>) -> usize {
    app.frame(FrameIn::new(events).after(0.1));
    drawn(&app.frame(FrameIn::idle().after(0.1)))
}

/// The bar's query on screen, as the platform is told of it.
fn query_rect(out: &FullOutput) -> Rect {
    let ime = out.platform_output.ime.expect("the input method is on");
    ime.rect
}

/// The bar's frame: the smallest filled rect around its `Find` label.
fn bar_frame(out: &FullOutput) -> Rect {
    let (_, find) = text(out, "Find");
    shapes(out)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Rect(r) if r.fill.a() > 0 && r.rect.contains_rect(find) => Some(r.rect),
            _ => None,
        })
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("the bar has a frame")
}

#[test]
fn a_cut_paste_shows_a_notice_in_the_search_bar() {
    assert_eq!(
        SEARCH_CUT_NOTICE,
        "Search text cut at 4,096 bytes; the rest is not searched."
    );
    // What fits is not cut; a copied line's newline does not count.
    for fits in [full(), full() + "\n"] {
        assert_eq!(after(&mut bar_open(), vec![paste(fits)]), 0);
    }

    let mut app = chromed(bar_open());
    assert_eq!(after(&mut app, vec![paste(full() + "b")]), 1);
    let out = app.frame(FrameIn::idle().after(0.1));
    let (galley, notice) = text(&out, SEARCH_CUT_NOTICE);
    assert!(!galley.elided, "there is room for all of it");
    let colors = galley.job.sections.iter().map(|s| s.format.color);
    assert_eq!(colors.collect::<Vec<_>>(), [app.chrome.warn_text]);
    assert!(notice.top() >= query_rect(&out).bottom(), "under the query");
    let frame = bar_frame(&out);
    assert!(frame.contains_rect(notice), "{notice:?} in {frame:?}");

    // It stays until something is deleted.
    let alt_r = press_with(Key::R, Modifiers::ALT);
    assert_eq!(after(&mut app, vec![alt_r]), 1, "Alt+R");
    assert_eq!(after(&mut app, vec![press(Key::Enter)]), 1, "Enter");
    assert_eq!(after(&mut app, vec![press(Key::Backspace)]), 0);

    // An input method's commit is cut as a paste is. A bar opened again is
    // empty.
    let mut app = bar_open();
    assert_eq!(after(&mut app, vec![paste(full()), commit("你")]), 1);
    app.end_mode();
    assert_eq!(after(&mut app, Vec::new()), 0, "closed");
    app.open_search(term(1));
    assert_eq!(after(&mut app, Vec::new()), 0, "opened again");
}

#[test]
fn the_notice_does_not_move_the_query() {
    let mut app = chromed(bar_open());
    assert_eq!(after(&mut app, vec![paste(full())]), 0);
    let before = app.frame(FrameIn::idle().after(0.1));
    // In the first frame with the notice and in those after it.
    for events in [vec![typed("b")], Vec::new(), Vec::new()] {
        let out = app.frame(FrameIn::new(events).after(0.1));
        assert_eq!(drawn(&out), 1);
        assert_eq!(query_rect(&out), query_rect(&before));
        let (was, is) = (bar_frame(&before), bar_frame(&out));
        assert_eq!((is.x_range(), is.top()), (was.x_range(), was.top()));
        assert!(is.bottom() > was.bottom(), "the bar grows downwards");
    }
}

#[test]
fn the_notice_is_no_wider_than_the_bars_first_line() {
    // Characters with no width: the first line is its shortest.
    let no_width = "\u{200b}".repeat(MAX_SEARCH_PATTERN / 3);
    let mut app = chromed(bar_open());
    assert_eq!(after(&mut app, vec![paste(no_width.clone())]), 0);
    let before = bar_frame(&app.frame(FrameIn::idle().after(0.1)));
    assert_eq!(after(&mut app, vec![paste(no_width)]), 1);
    // A long preedit widens the line; when it ends the notice does not keep
    // the bar wide.
    let wide = bar_frame(&app.frame(FrameIn::new(vec![preedit(&"nihao".repeat(9))]).after(0.1)));
    assert!(wide.width() > before.width() + 100.0, "{wide:?}");
    assert_eq!(after(&mut app, vec![preedit("")]), 1);
    let out = app.frame(FrameIn::idle().after(0.1));
    let (galley, notice) = text(&out, SEARCH_CUT_NOTICE);
    assert!(galley.elided);
    assert_eq!(galley.rows.len(), 1);
    let frame = bar_frame(&out);
    assert_eq!(frame.x_range(), before.x_range());
    assert!(frame.contains_rect(notice), "{notice:?} in {frame:?}");
}

/// Pastes `text` into the Overview's search box as the user does: the Paste
/// chord, then the clipboard's answer two frames later. Returns how many times
/// the notice is drawn.
fn paste_in_box(app: &mut ClientApp, text: &str) -> usize {
    let chord = press_with(Key::V, Modifiers::CTRL | Modifiers::SHIFT);
    app.frame(FrameIn::new(vec![chord]).after(0.1));
    app.frame(FrameIn::idle().after(0.1));
    after(app, vec![paste(text)])
}

/// The Overview's query, and where the notice is among its rows.
fn listed(app: &ClientApp) -> (String, Vec<usize>) {
    let ov = app.overview.as_ref().expect("the Overview is open");
    let is_notice = |r: &Row| matches!(r, Row::Notice { text, .. } if text == SEARCH_CUT_NOTICE);
    let rows = ov.rows();
    let at = (0..rows.len()).filter(|&i| is_notice(&rows[i])).collect();
    (ov.list_options().query, at)
}

/// Takes the Overview's view again, cut by the server and with crash
/// protection `off`.
fn take_view(app: &mut ClientApp, off: Option<CrashProtectionOffView>) {
    let mut view = witty_view(app);
    view.crash_protection_off = off;
    view.truncated = true;
    app.overview_view(view);
}

#[test]
fn a_cut_paste_shows_a_notice_in_the_overview() {
    let mut app = box_open();
    assert_eq!(paste_in_box(&mut app, &(full() + "b")), 1);
    for group in [GroupBy::Status, GroupBy::Workspace] {
        app.overview.as_mut().expect("open").set_group(group);
        // After the crash notice, before the server's own cut.
        for (off, at) in [(None, 0), (Some(CrashProtectionOffView::KeeperLost), 1)] {
            take_view(&mut app, off);
            assert_eq!(after(&mut app, Vec::new()), 1, "{group:?}");
            assert_eq!(listed(&app), (full(), vec![at]), "{group:?}");
        }
    }

    // Closed and opened again: the search is there, whole as far as the box
    // knows.
    app.close_overview();
    app.open_overview(OverviewRequest::Show);
    take_view(&mut app, None);
    assert_eq!(after(&mut app, Vec::new()), 0);
    assert_eq!(listed(&app), (full(), vec![]));

    // Escape clears the search and the notice, and keeps the Overview open.
    let mut app = box_open();
    assert_eq!(paste_in_box(&mut app, &(full() + "b")), 1);
    assert_eq!(after(&mut app, vec![press(Key::Escape)]), 0);
    assert_eq!(listed(&app), (String::new(), vec![]));

    // The cap is in bytes.
    let mut app = box_open();
    let wide = "é".repeat(MAX_SEARCH_PATTERN / 2);
    assert_eq!(paste_in_box(&mut app, &wide), 0);
    assert_eq!(listed(&app), (wide.clone(), vec![]));
    assert_eq!(paste_in_box(&mut app, "é"), 1);
    assert_eq!(listed(&app), (wide, vec![0]));
}

#[test]
fn a_full_box_that_drops_a_key_says_so() {
    let mut app = box_open();
    assert_eq!(after(&mut app, vec![typed(&full())]), 0);
    assert_eq!(listed(&app), (full(), vec![]));
    assert_eq!(after(&mut app, vec![typed("b")]), 1);
    assert_eq!(listed(&app), (full(), vec![0]), "the query is unchanged");
    assert_eq!(after(&mut app, vec![press(Key::Backspace)]), 0);
    assert_eq!(listed(&app), (full()[1..].to_owned(), vec![]));
}
