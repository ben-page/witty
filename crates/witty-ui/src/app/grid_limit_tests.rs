//! A pane asks the server for no more rows than the renderer draws (#403): a size one instance
//! buffer cannot hold is never requested, for a pane or the scratch terminal.

use witty_protocol::SplitDir;
use witty_render::GridLimit;

use super::ClientApp;
use super::overview_tests::{pane_size, resize, size_msgs};
use super::test_support::{split, term, term_view, with_scratch};

/// A window with panes 1 and 2 side by side and the scratch terminal 3 over them, under `limit`.
fn app_under(limit: GridLimit) -> ClientApp {
    let mut app = ClientApp::for_test();
    app.grid_limit = limit;
    app.show(with_scratch(
        split(SplitDir::Right, term(1), term(2)),
        term(3),
    ));
    for t in 1..=3 {
        app.add_term(term(t), term_view(80, 24, 0, 0));
    }
    app.take_sent();
    app
}

/// A limit from a buffer size, found by search, that cuts a `cols` by `rows` grid to about half
/// its rows.
pub(super) fn half_limit(cols: u16, rows: u16) -> GridLimit {
    (1u64..=1 << 20)
        .map(|k| GridLimit::from_buffer_size(k * 1024))
        .find(|l| l.rows(cols, rows) >= rows / 2)
        .expect("some buffer holds half the rows")
}

/// The natural sizes under no limit.
fn natural() -> ((u16, u16), (u16, u16)) {
    let mut app = app_under(GridLimit::NONE);
    app.frame(vec![]);
    (pane_size(&app, term(1)), pane_size(&app, term(3)))
}

fn sizes_sent(limit: GridLimit) -> Vec<witty_protocol::ClientMsg> {
    let mut app = app_under(limit);
    app.frame(vec![]);
    size_msgs(app.take_sent())
}

#[test]
fn a_pane_asks_for_the_rows_the_renderer_draws() {
    let ((cols, rows), (scratch_cols, scratch_rows)) = natural();
    let limit = half_limit(scratch_cols, scratch_rows);
    let fit = limit.rows(cols, rows);
    assert!(fit < rows, "precondition: {fit} of {rows} rows fit");
    let sent = sizes_sent(limit);
    for t in [1, 2] {
        assert!(
            sent.contains(&resize(term(t), (cols, fit))),
            "pane {t}: {sent:?}"
        );
    }
}

#[test]
fn the_wider_scratch_terminal_asks_for_fewer_rows_than_a_pane() {
    let ((cols, rows), (scratch_cols, scratch_rows)) = natural();
    assert!(scratch_cols > cols, "precondition: the scratch is wider");
    let limit = half_limit(scratch_cols, scratch_rows);
    let (pane_fit, scratch_fit) = (
        limit.rows(cols, rows),
        limit.rows(scratch_cols, scratch_rows),
    );
    assert!(
        scratch_fit < scratch_rows,
        "precondition: the scratch is cut"
    );
    assert_ne!(
        pane_fit, scratch_fit,
        "precondition: they fit different rows"
    );
    let sent = sizes_sent(limit);
    assert!(
        sent.contains(&resize(term(1), (cols, pane_fit))),
        "{sent:?}"
    );
    assert!(
        sent.contains(&resize(term(3), (scratch_cols, scratch_fit))),
        "{sent:?}"
    );
}

#[test]
fn no_limit_keeps_the_natural_sizes() {
    let mut app = app_under(GridLimit::NONE);
    app.frame(vec![]);
    let sizes = [1, 2, 3].map(|t| pane_size(&app, term(t)));
    let sent = size_msgs(app.take_sent());
    for (t, size) in [1, 2, 3].into_iter().zip(sizes) {
        assert!(sent.contains(&resize(term(t), size)), "{t}: {sent:?}");
    }
}

#[test]
fn a_buffer_too_small_for_one_row_asks_for_one_row() {
    let ((cols, _), _) = natural();
    let sent = sizes_sent(GridLimit::from_buffer_size(1));
    assert!(sent.contains(&resize(term(1), (cols, 1))), "{sent:?}");
    assert!(
        sent.iter()
            .all(|m| !matches!(m, witty_protocol::ClientMsg::Resize { rows: 0, .. })),
        "{sent:?}"
    );
}

#[test]
fn resize_sends_new_cell_pixels_even_when_grid_dimensions_stay_fixed() {
    let mut tracker = crate::term_view::ResizeTracker::default();
    let send = |tracker: &mut crate::term_view::ResizeTracker, px| {
        tracker.measured(term(1), (80, 24), Some((80, 24)), true, Some(px))
    };
    assert_eq!(send(&mut tracker, (8, 16)), Some((80, 24)));
    assert_eq!(send(&mut tracker, (8, 16)), None);
    assert_eq!(send(&mut tracker, (9, 18)), Some((80, 24)));
    assert_eq!(send(&mut tracker, (9, 18)), None);
}
