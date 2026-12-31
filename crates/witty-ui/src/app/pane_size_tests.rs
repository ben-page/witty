//! When a pane sends its terminal's size: as its window changes while the
//! terminal is at the size it last sent; once something else resized the
//! terminal (typing into a preview), only while its window is in use. Until
//! then the pane draws the terminal at its own size, bottom-left, and the
//! pointer and the input method's caret find its cells there.

use egui::{Key, Rect, pos2, vec2};
use witty_protocol::{LayoutNode, MouseKind, MouseMode, ServerMsg, SplitDir, TermUpdate};

use super::ClientApp;
use super::overview_tests::{move_keyboard, pane_size, resize, size_msgs, with_preview};
use super::pointer_tests::reports;
use super::test_support::{AREA, CELL_PX, FrameIn, split, tabs, term};
use crate::cell::Cell;
use crate::ime::cursor_rect;
use crate::mirror::test_views::update;
use crate::overview::KeyboardAt;
use crate::test_events::{preedit, press, text};

/// Terminal `t`'s screen at `seq`, at `size` (columns, rows).
pub(super) fn sized(t: u64, seq: u64, (cols, rows): (u16, u16)) -> TermUpdate {
    let mut u = update(t, seq);
    u.cols = cols;
    u.rows = rows;
    u
}

/// A size no pane of [`AREA`] has: what a preview's box resized a terminal to.
pub(super) const TAKEN: (u16, u16) = (20, 10);

/// Tells `app` that terminals 1 and 2 are at their panes' sizes at `seq`:
/// the server applied what the window sent.
fn applied(app: &mut ClientApp, seq: u64) {
    for t in [1, 2] {
        let size = pane_size(app, term(t));
        app.deliver(ServerMsg::TermUpdate(sized(t, seq, size)));
    }
}

/// A focused window showing terminals 1 and 2 side by side, both at their
/// panes' sizes, with nothing left to send.
pub(super) fn sized_split() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.frame(FrameIn::idle());
    assert_eq!(size_msgs(app.take_sent()).len(), 2, "both panes sized");
    applied(&mut app, 1);
    app.frame(FrameIn::idle());
    assert_eq!(size_msgs(app.take_sent()), vec![]);
    app
}

/// `app`'s workspace with the split moved to 0.3 (the panes change size).
fn split_moved() -> witty_protocol::WorkspaceView {
    let mut ws = split(SplitDir::Right, term(1), term(2));
    ws.tabs[0].layout_mut().expect("terminal tab").nodes = [
        LayoutNode::Split {
            dir: SplitDir::Right,
            ratio: 0.3,
        },
        LayoutNode::Leaf(term(1)),
        LayoutNode::Leaf(term(2)),
    ]
    .into();
    ws
}

#[test]
fn a_window_in_use_takes_its_size_back() {
    let mut app = sized_split();
    app.deliver(ServerMsg::TermUpdate(sized(1, 2, TAKEN)));
    app.frame(FrameIn::idle());
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(1), pane_size(&app, term(1)))]
    );
    // Once: more updates at that size ask nothing more.
    app.deliver(ServerMsg::TermUpdate(sized(1, 3, TAKEN)));
    app.frame(FrameIn::idle());
    assert_eq!(size_msgs(app.take_sent()), vec![]);
}

#[test]
fn an_unfocused_window_leaves_a_taken_size_alone() {
    let mut app = sized_split();
    app.frame(FrameIn::idle().focused(false));
    app.deliver(ServerMsg::TermUpdate(sized(1, 2, TAKEN)));
    for _ in 0..2 {
        app.frame(FrameIn::idle().focused(false));
    }
    assert_eq!(size_msgs(app.take_sent()), vec![]);
    app.frame(FrameIn::idle());
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(1), pane_size(&app, term(1)))]
    );
}

#[test]
fn a_window_with_the_overview_open_takes_nothing_back() {
    let mut app = with_preview();
    applied(&mut app, 1);
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent();
    // The preview resized terminal 1, then the panes change size under the
    // Overview: terminal 2's size goes out, terminal 1's does not.
    app.deliver(ServerMsg::TermUpdate(sized(1, 2, TAKEN)));
    app.show(split_moved());
    for _ in 0..2 {
        app.frame(FrameIn::idle().after(0.1));
    }
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(2), pane_size(&app, term(2)))]
    );
}

#[test]
fn an_unfocused_window_keeps_sending_its_own_changes() {
    let mut app = sized_split();
    let smaller = Rect::from_min_size(AREA.min, AREA.size() - vec2(120.0, 64.0));
    app.frame(FrameIn::idle().focused(false).screen(smaller));
    let sizes = (pane_size(&app, term(1)), pane_size(&app, term(2)));
    assert_ne!(sizes.0, (0, 0));
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(1), sizes.0), resize(term(2), sizes.1)]
    );
}

#[test]
fn a_terminal_newly_shown_at_another_size_is_sized_while_unfocused() {
    let mut app = ClientApp::for_test();
    app.show(tabs(&[(1, 1)], 0));
    app.frame(FrameIn::idle().focused(false));
    app.take_sent();
    // A tab moves in from another window, its terminal at a size set there.
    app.deliver(ServerMsg::Workspace(tabs(&[(1, 1), (3, 3)], 1)));
    app.deliver(ServerMsg::TermUpdate(sized(3, 1, TAKEN)));
    app.frame(FrameIn::idle().focused(false));
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(3), pane_size(&app, term(3)))]
    );
}

#[test]
fn a_takeover_coalesced_with_the_panes_own_resize_is_taken_back() {
    let mut app = sized_split();
    let smaller = Rect::from_min_size(AREA.min, AREA.size() - vec2(120.0, 64.0));
    app.frame(FrameIn::idle().screen(smaller));
    assert_eq!(size_msgs(app.take_sent()).len(), 2, "both panes sized");
    // The next update shows a preview's size, never the pane's: the server
    // applied both before it pushed the screen.
    app.deliver(ServerMsg::TermUpdate(sized(1, 2, TAKEN)));
    app.frame(FrameIn::idle().screen(smaller));
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(1), pane_size(&app, term(1)))]
    );
}

#[test]
fn closing_the_overview_after_typing_into_its_own_terminal_takes_the_size_back() {
    let mut app = with_preview();
    applied(&mut app, 1);
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(FrameIn::idle().after(0.1));
    // As the render pass prepares the preview's box.
    let (_, grid) = app.overview_layout(AREA, AREA).expect("open");
    let fit = app.preview_fit(grid);
    app.preview_grid(grid);
    app.take_sent();
    app.frame(FrameIn::new(vec![press(Key::A), text("a")]).after(0.1));
    assert_eq!(size_msgs(app.take_sent()), [resize(term(1), fit)]);
    app.deliver(ServerMsg::TermUpdate(sized(1, 2, fit)));
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(size_msgs(app.take_sent()), vec![], "the Overview is open");
    // Focused with the Overview closed: the window is in use.
    app.close_overview();
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(1), pane_size(&app, term(1)))]
    );
}

#[test]
fn closing_the_overview_of_an_unfocused_window_gives_its_own_terminals_size_back() {
    let mut app = with_preview();
    applied(&mut app, 1);
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(FrameIn::idle().after(0.1));
    let (_, grid) = app.overview_layout(AREA, AREA).expect("open");
    let fit = app.preview_fit(grid);
    app.preview_grid(grid);
    app.take_sent();
    app.frame(FrameIn::new(vec![press(Key::A), text("a")]).after(0.1));
    assert_eq!(size_msgs(app.take_sent()), [resize(term(1), fit)]);
    app.deliver(ServerMsg::TermUpdate(sized(1, 2, fit)));
    // The window lost focus: its pane takes nothing back, so the preview gives the size back as it closes.
    app.frame(FrameIn::idle().after(0.1).focused(false));
    app.take_sent();
    app.close_overview();
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(1), pane_size(&app, term(1)))]
    );
    app.frame(FrameIn::idle().after(0.1).focused(false));
    assert_eq!(size_msgs(app.take_sent()), vec![], "once");
}

/// Where terminal 1's pane draws it at [`TAKEN`]: 20 x 10 cells of
/// [`CELL_PX`] (one pixel per point), on the pane grid's bottom-left corner.
pub(super) fn taken_rect(app: &ClientApp) -> Rect {
    let grid = app.pane_rects(term(1)).0;
    let size = vec2(
        f32::from(TAKEN.0) * CELL_PX.0,
        f32::from(TAKEN.1) * CELL_PX.1,
    );
    Rect::from_min_size(pos2(grid.left(), grid.bottom() - size.y), size)
}

/// The middle of cell `cell` of a grid drawn at `drawn`.
fn cell_middle(drawn: Rect, cell: Cell) -> egui::Pos2 {
    drawn.min
        + vec2(
            (f32::from(cell.col) + 0.5) * CELL_PX.0,
            (f32::from(cell.row) + 0.5) * CELL_PX.1,
        )
}

/// [`sized_split`] with terminal 1 resized to [`TAKEN`] by something else
/// (at `seq` 2, in `u`), and a frame drawn with the window not in use.
pub(super) fn taken_while_away(u: impl FnOnce(&mut TermUpdate)) -> ClientApp {
    let mut app = sized_split();
    app.frame(FrameIn::idle().focused(false));
    let mut taken = sized(1, 2, TAKEN);
    u(&mut taken);
    app.deliver(ServerMsg::TermUpdate(taken));
    app.frame(FrameIn::idle().focused(false));
    app.take_sent();
    app
}

/// What the paint, the pointer and the caret read (the paint itself is
/// `gpu_tests::paint`'s, as a frame paints only with a render state).
#[test]
fn a_smaller_terminal_is_drawn_bottom_left() {
    let app = taken_while_away(|_| {});
    assert_eq!(app.drawn_grid(term(1)), taken_rect(&app));
    // Terminal 2, at its pane's size, is drawn on its pane's grid as before.
    assert_eq!(app.drawn_grid(term(2)), app.pane_rects(term(2)).0);
}

#[test]
fn a_click_in_an_anchored_pane_hits_the_cell_under_it() {
    let mut app = taken_while_away(|u| u.modes.mouse = MouseMode::Click);
    let cell = Cell { row: 1, col: 2 };
    let at = cell_middle(taken_rect(&app), cell);
    app.press_at(at);
    app.release_at(at);
    assert_eq!(
        reports(&app.take_sent()),
        [
            (term(1), MouseKind::Press, 0, cell),
            (term(1), MouseKind::Release, 0, cell),
        ]
    );
}

#[test]
fn the_input_methods_caret_is_on_the_anchored_cursor() {
    let mut app = taken_while_away(|u| {
        u.cursor.row = 3;
        u.cursor.col = 4;
        u.cursor.visible = true;
    });
    app.mirror.focus(term(1));
    let out = app
        .frame(vec![preedit("ni")])
        .platform_output
        .ime
        .expect("IME on");
    let drawn = taken_rect(&app);
    assert_eq!(out.rect, drawn);
    // The caret: after "ni", two columns right of the program's cursor.
    assert_eq!(out.cursor_rect, cursor_rect(drawn, CELL_PX, 1.0, 6, 3));
}

#[test]
fn a_larger_terminal_takes_clicks_on_the_rows_its_pane_shows() {
    // 10 columns and rows larger than the pane: about 10 of its top rows
    // are above the pane.
    let mut app = sized_split();
    app.frame(FrameIn::idle().focused(false));
    let (cols, rows) = pane_size(&app, term(1));
    let mut larger = sized(1, 2, (cols + 10, rows + 10));
    larger.modes.mouse = MouseMode::Click;
    app.deliver(ServerMsg::TermUpdate(larger));
    app.frame(FrameIn::idle().focused(false));
    app.take_sent();
    let grid = app.pane_rects(term(1)).0;
    let top = grid.bottom() - f32::from(rows + 10) * CELL_PX.1;
    let drawn = Rect::from_min_max(pos2(grid.left(), top), grid.right_bottom());
    // The row under the pane's top edge, maybe partly hidden.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a whole, small, non-negative count of rows"
    )]
    let top_shown = ((grid.top() - top) / CELL_PX.1).floor() as u16;
    assert!((9..=10).contains(&top_shown), "{top_shown}");
    // A cell it shows is the one under the pointer; a release held far above
    // the pane is at the top row it shows, never one hidden above it.
    let cell = Cell { row: 12, col: 3 };
    let at = cell_middle(drawn, cell);
    app.press_at(at);
    app.release_at(pos2(at.x, grid.top() - 100.0));
    assert_eq!(
        reports(&app.take_sent()),
        [
            (term(1), MouseKind::Press, 0, cell),
            (
                term(1),
                MouseKind::Release,
                0,
                Cell {
                    row: top_shown,
                    col: 3
                }
            ),
        ]
    );
}

#[test]
fn a_size_the_pane_asked_for_and_not_yet_got_is_drawn_on_its_grid() {
    // New panes: the server's first screens are at its first size, 80 x 24,
    // until the panes' sizes land.
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Right, term(1), term(2)));
    app.frame(FrameIn::idle());
    assert_eq!(size_msgs(app.take_sent()).len(), 2, "both panes sized");
    for t in [1, 2] {
        app.deliver(ServerMsg::TermUpdate(sized(t, 1, (80, 24))));
    }
    app.frame(FrameIn::idle());
    assert_ne!(pane_size(&app, term(1)), (80, 24));
    for t in [1, 2] {
        assert_eq!(app.drawn_grid(term(t)), app.pane_rects(term(t)).0, "{t}");
    }
    // The sizes land; then the window shrinks, and its new sizes are in
    // flight while the screens show the old ones.
    applied(&mut app, 2);
    app.frame(FrameIn::idle());
    let smaller = Rect::from_min_size(AREA.min, AREA.size() - vec2(120.0, 64.0));
    app.frame(FrameIn::idle().screen(smaller));
    assert_eq!(
        size_msgs(app.take_sent()).len(),
        2,
        "both panes sized again"
    );
    app.frame(FrameIn::idle().screen(smaller));
    for t in [1, 2] {
        assert_eq!(app.drawn_grid(term(t)), app.pane_rects(term(t)).0, "{t}");
    }
}

#[test]
fn a_press_beside_an_anchored_terminal_only_focuses_its_pane() {
    for reads in [true, false] {
        let mut app = taken_while_away(|u| {
            if reads {
                u.modes.mouse = MouseMode::Click;
            }
        });
        app.mirror.focus(term(2));
        // A selection made before, in terminal 1.
        let start = witty_protocol::Pos::new(witty_protocol::ScreenView::Primary, 0, 0);
        app.selection
            .set(Some(crate::selection::Selection::new(term(1), start)));
        // Over the pane's background above terminal 1's drawn grid.
        let at = taken_rect(&app).center_top() - vec2(0.0, 2.0 * CELL_PX.1);
        assert!(app.pane_rects(term(1)).0.contains(at));
        app.press_at(at);
        app.release_at(at);
        assert_eq!(app.key_target(), Some(term(1)), "reads {reads}: focused");
        assert_eq!(reports(&app.take_sent()), [], "reads {reads}: no report");
        // As a press in a pane's margin would: one that would select clears the
        // selection, one a program would read leaves it.
        assert_eq!(
            app.selection.current().is_some(),
            reads,
            "reads {reads}: the selection"
        );
    }
}

#[test]
fn a_click_in_a_pane_at_its_size_hits_the_cell_from_the_grid_top_left() {
    // The terminal at its pane's size: drawn on the pane's grid, placed here
    // from the grid rect, not from the drawn one.
    let mut app = sized_split();
    let mut u = sized(1, 2, pane_size(&app, term(1)));
    u.modes.mouse = MouseMode::Click;
    app.deliver(ServerMsg::TermUpdate(u));
    app.frame(FrameIn::idle());
    app.take_sent();
    let cell = Cell { row: 4, col: 7 };
    let at = cell_middle(app.pane_rects(term(1)).0, cell);
    app.press_at(at);
    app.release_at(at);
    assert_eq!(
        reports(&app.take_sent()),
        [
            (term(1), MouseKind::Press, 0, cell),
            (term(1), MouseKind::Release, 0, cell),
        ]
    );
}

#[test]
fn a_take_back_the_window_never_saw_land_goes_out_again_when_focused() {
    let mut app = sized_split();
    app.deliver(ServerMsg::TermUpdate(sized(1, 2, TAKEN)));
    app.frame(FrameIn::idle());
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(1), pane_size(&app, term(1)))],
        "taken back"
    );
    // Before that lands here, the window is left and the preview types again:
    // the next screen the window sees is the preview's size once more.
    app.frame(FrameIn::idle().focused(false));
    app.deliver(ServerMsg::TermUpdate(sized(1, 3, TAKEN)));
    app.frame(FrameIn::idle().focused(false));
    assert_eq!(size_msgs(app.take_sent()), vec![]);
    // Focused again: the window takes its size back again.
    app.frame(FrameIn::idle());
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(1), pane_size(&app, term(1)))]
    );
}

#[test]
fn a_take_back_a_hidden_window_never_saw_land_goes_out_again_when_focused() {
    let mut app = sized_split();
    app.deliver(ServerMsg::TermUpdate(sized(1, 2, TAKEN)));
    app.frame(FrameIn::idle());
    let own = [resize(term(1), pane_size(&app, term(1)))];
    assert_eq!(size_msgs(app.take_sent()), own, "taken back");
    // Hidden before that lands here, so no pass draws it while it is away. The preview types again.
    app.frame(FrameIn::idle().hidden().focused(false));
    app.deliver(ServerMsg::TermUpdate(sized(1, 3, TAKEN)));
    app.frame(FrameIn::idle().hidden().focused(false));
    assert_eq!(size_msgs(app.take_sent()), vec![]);
    // Restored with the focus: the window takes its size back again, once.
    for sent in [&own[..], &[]] {
        app.frame(FrameIn::idle());
        assert_eq!(size_msgs(app.take_sent()), sent);
    }
}

#[test]
fn the_caret_of_a_larger_terminal_stays_in_its_pane() {
    let mut app = sized_split();
    app.frame(FrameIn::idle().focused(false));
    let (cols, rows) = pane_size(&app, term(1));
    let mut larger = sized(1, 2, (cols + 10, rows + 10));
    // The cursor in the columns past the pane's right edge.
    larger.cursor.row = rows + 5;
    larger.cursor.col = cols + 5;
    larger.cursor.visible = true;
    app.deliver(ServerMsg::TermUpdate(larger));
    app.frame(FrameIn::idle().focused(false));
    app.mirror.focus(term(1));
    let out = app
        .frame(vec![preedit("ni")])
        .platform_output
        .ime
        .expect("IME on");
    let grid = app.pane_rects(term(1)).0;
    assert_eq!(out.rect, grid, "all of the grid shows the terminal");
    assert!(
        grid.contains_rect(out.cursor_rect),
        "{:?} in {grid:?}",
        out.cursor_rect
    );
}
