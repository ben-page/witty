//! The pointer routing's tests, through the real `ClientApp` (see
//! `test_support`). The helpers shared by the children live here; each child holds one topic:
//!
//! - `presses`: what a press reaches, the first frame after a dialog closes, menu mode over the Overview.
//! - `presses_overview`: what a press reaches while the Overview or a dialog owns input.
//! - `drags`: drags that save their result or follow the pointer.
//! - `drags_end`: drags that end with their tab, terminal, bar, dialog or Overview.
//! - `lost`: lost releases and focus loss for drags.
//! - `lost_held`: lost releases and focus loss for held presses.
//! - `lost_selection`: lost releases, focus loss and dialogs for the selection drag; focus loss in
//!   order with the presses.
//! - `reports`: mouse reports and the row-and-column test.
//! - `selection`: clicks, words, block selection.
//! - `edge_scroll`: a selection drag held past a pane's top or bottom edge keeps scrolling.

use egui::{Rect, pos2};
use witty_protocol::{
    ClientMsg, LayoutNode, MouseKind, MouseMode, SplitDir, TabView, TerminalId, WorkspaceView,
};

use super::ClientApp;
use super::panes::pane_lane;
use super::test_support::{FrameIn, split, term, term_view};
use crate::cell::Cell;
use crate::panes::panel_edge;
use crate::scrollbar::{Scrollback, target_offset, thumb};

mod drags;
mod drags_end;
mod edge_scroll;
mod lost;
mod lost_held;
mod lost_selection;
mod presses;
mod presses_overview;
mod reports;
mod selection;

/// The rows of [`stacked_with_panel`]'s screens: fewer than their panes
/// hold, so a pane hides none of them (a screen taller than its pane shows
/// its bottom rows) and they are drawn on their panes' bottom edges.
pub(super) const ROWS: u16 = 20;

/// Terminal 1 above terminal 2, with terminal 1's activity panel open (on
/// the default right side), each 80 × [`ROWS`]. Neither scrolls back nor
/// reports the mouse.
pub(super) fn stacked_with_panel() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Down, term(1), term(2)));
    app.add_term(term(1), term_view(80, ROWS, 0, 0));
    app.add_term(term(2), term_view(80, ROWS, 0, 0));
    app.open_panel(term(1));
    // A frame lays the window out (its chrome included), as positions are read from it; what
    // the first frame sends by itself is dropped.
    app.settle();
    app
}

/// The first separator's grab band.
pub(super) fn grab(app: &ClientApp) -> Rect {
    let g = app.mirror.separators()[0].grab;
    Rect::from_min_size(pos2(g.x, g.y), egui::vec2(g.w, g.h))
}

/// `term`'s panel drag handle.
pub(super) fn edge(app: &ClientApp, term: TerminalId) -> Rect {
    panel_edge(app.panel_rect(term), app.settings.get().activity_panel.side)
}

/// `term`'s scrollbar lane.
pub(super) fn lane(app: &ClientApp, term: TerminalId) -> Rect {
    let (inner, outer) = app.pane_rects(term);
    pane_lane(inner, outer).expect("a lane")
}

/// What `term`'s bar shows as its screen is now.
pub(super) fn scrollback_of(app: &ClientApp, term: TerminalId) -> Scrollback {
    let v = &app.mirror.term(term).expect("a screen");
    Scrollback {
        rows: v.grid.rows(),
        history: v.history,
        offset: v.viewport_offset,
    }
}

/// `term`'s thumb as its screen is now.
pub(super) fn thumb_of(app: &ClientApp, term: TerminalId) -> Rect {
    thumb(lane(app, term), &scrollback_of(app, term)).expect("a thumb")
}

/// The offset a drag of `term`'s thumb, grabbed at its middle, asks for
/// with the pointer at `y`, as `term`'s screen is now.
pub(super) fn drag_target(app: &ClientApp, term: TerminalId, y: f32) -> u32 {
    let grab_dy = thumb_of(app, term).height() / 2.0;
    target_offset(lane(app, term), &scrollback_of(app, term), grab_dy, y)
}

pub(super) fn scroll_to_offset(offset: u32) -> ClientMsg {
    ClientMsg::ScrollToOffset {
        term: term(1),
        offset,
    }
}

pub(super) fn is_mouse_press(m: &ClientMsg, to: TerminalId) -> bool {
    matches!(m, ClientMsg::Mouse { term, event } if *term == to && event.kind == MouseKind::Press)
}

/// Terminal 2 reports mouse motion: a move over it is sent when nothing
/// swallows it.
pub(super) fn terminal_2_reports(app: &mut ClientApp) {
    for n in [2, 3] {
        let mut v = term_view(80, ROWS, 0, 0);
        v.modes.mouse = MouseMode::Motion;
        app.add_term(term(n), v);
    }
}

pub(super) fn is_mouse_move(m: &ClientMsg, to: TerminalId) -> bool {
    matches!(m, ClientMsg::Mouse { term, event } if *term == to && event.kind == MouseKind::Move)
}

/// The centre of terminal 1's cell (`col`, `row`).
pub(super) fn cell_point(app: &ClientApp, col: u16, row: u16) -> egui::Pos2 {
    let (w, h) = super::test_support::CELL_PX;
    app.drawn_grid(term(1)).min + egui::vec2((f32::from(col) + 0.5) * w, (f32::from(row) + 0.5) * h)
}

/// Double-clicks terminal 1's cell (`col`, 0) and leaves the button down:
/// the id of the word-span request it sent.
pub(super) fn double_click_held(app: &mut ClientApp, col: u16) -> u32 {
    let p = cell_point(app, col, 0);
    app.take_sent();
    for pressed in [true, false, true] {
        // Inside the multi-click window.
        app.frame(
            FrameIn::new(vec![egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }])
            .after(0.1),
        );
    }
    let requests: Vec<u32> = app
        .take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::Span { request, .. } => Some(request),
            _ => None,
        })
        .collect();
    match requests.as_slice() {
        [request] => *request,
        _ => panic!("one word-span request, got {requests:?}"),
    }
}

/// The server's answer to word-span `request` in terminal 1: the word on
/// row 0 from `start` to `end`, both included.
pub(super) fn word_span(request: u32, start: u32, end: u32) -> witty_protocol::ServerMsg {
    use witty_protocol::{Pos, PosRange, ScreenView};
    witty_protocol::ServerMsg::Span {
        term: term(1),
        request,
        range: Some(PosRange::new(
            Pos::new(ScreenView::Primary, 0, start),
            Pos::new(ScreenView::Primary, 0, end),
        )),
    }
}

/// Terminal 1's selected span, as offsets on row 0.
pub(super) fn selected_offsets(app: &ClientApp) -> (u32, u32) {
    let range = app.selection.current().expect("a selection").range();
    assert_eq!((range.start.line, range.end.line), (0, 0), "{range:?}");
    (range.start.offset, range.end.offset)
}

/// A mouse report: its terminal, kind, button and cell.
pub(super) type Report = (TerminalId, MouseKind, u8, Cell);

/// The mouse reports in `sent`, in order.
pub(super) fn reports(sent: &[ClientMsg]) -> Vec<Report> {
    sent.iter()
        .filter_map(|m| match m {
            ClientMsg::Mouse { term, event } => {
                let cell = Cell {
                    row: event.row,
                    col: event.col,
                };
                Some((*term, event.kind, event.button, cell))
            }
            _ => None,
        })
        .collect()
}

/// Terminals 1, 2 and 3 report mouse motion.
pub(super) fn all_report(app: &mut ClientApp) {
    terminal_2_reports(app);
    let mut v = term_view(80, ROWS, 0, 0);
    v.modes.mouse = MouseMode::Motion;
    app.add_term(term(1), v);
}

/// Presses the primary button over terminal 2 and drags it to another
/// cell: the cell last reported for the press.
pub(super) fn hold_over_2(app: &mut ClientApp) -> Cell {
    let p = app.pane_rects(term(2)).0.center();
    app.press_at(p);
    app.move_to(p + egui::vec2(30.0, 20.0));
    let sent = reports(&app.take_sent());
    match sent.as_slice() {
        [
            ..,
            (t, MouseKind::Press, 0, _),
            (_, MouseKind::Move, 0, cell),
        ] if *t == term(2) => *cell,
        _ => panic!("no press and drag reported: {sent:?}"),
    }
}

/// `ws` with a second tab, the active one, showing only terminal 3.
pub(super) fn on_other_tab(mut ws: WorkspaceView) -> WorkspaceView {
    let mut tab = TabView::default();
    tab.content = witty_protocol::TabContentView::Terminals {
        layout: witty_protocol::LayoutView {
            nodes: [LayoutNode::Leaf(term(3))].into(),
        },
        focused: term(3),
    };
    ws.tabs.try_push(tab).expect("within the cap");
    ws.active_tab = 1;
    ws
}
