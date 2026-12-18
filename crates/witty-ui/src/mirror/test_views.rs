//! Workspace views and terminal screens for tests, built without a window:
//! [`crate::mirror`]'s tests and the window's (`app::test_support`
//! re-exports them) use the same ones.

use witty_protocol::{
    CursorView, LayoutNode, Pos, RowBuilder, ScratchView, ScreenView, SplitDir, Style, TabView,
    TermUpdate, TerminalId, WorkspaceView,
};

use crate::term_view::TermView;

/// Terminal `n`.
pub(crate) fn term(n: u64) -> TerminalId {
    TerminalId::from(n)
}

/// A workspace with one tab: `a` and `b` split half and half, `b` to the
/// right of `a` (`SplitDir::Right`) or below it (`SplitDir::Down`).
pub(crate) fn split(dir: SplitDir, a: TerminalId, b: TerminalId) -> WorkspaceView {
    let mut tab = TabView::default();
    tab.content = witty_protocol::TabContentView::Terminals {
        layout: witty_protocol::LayoutView {
            nodes: [
                LayoutNode::Split { dir, ratio: 0.5 },
                LayoutNode::Leaf(a),
                LayoutNode::Leaf(b),
            ]
            .into(),
        },
        focused: a,
    };
    let mut ws = WorkspaceView::default();
    ws.tabs.try_push(tab).expect("within the cap");
    ws
}

/// A workspace of one-terminal tabs, in order: each `(tab, n)` is tab id
/// `tab` holding terminal `n`, focused; the tab at index `active` is shown.
pub(crate) fn tabs(tabs: &[(u64, u64)], active: u32) -> WorkspaceView {
    let mut ws = WorkspaceView::default();
    for &(id, n) in tabs {
        let mut tab = TabView::default();
        tab.id = witty_protocol::TabId::from(id);
        tab.content = witty_protocol::TabContentView::Terminals {
            layout: witty_protocol::LayoutView {
                nodes: [LayoutNode::Leaf(term(n))].into(),
            },
            focused: term(n),
        };
        ws.tabs.try_push(tab).expect("within the cap");
    }
    ws.active_tab = active;
    ws
}

/// `ws` with `term` as its shown scratch terminal.
pub(crate) fn with_scratch(mut ws: WorkspaceView, term: TerminalId) -> WorkspaceView {
    let mut s = ScratchView::default();
    s.term = term;
    s.shown = true;
    ws.scratch = Some(s);
    ws
}

/// A primary-screen terminal of `cols` × `rows` with `history` lines of
/// scrollback, scrolled back `offset` lines, no mouse reporting. Its rows
/// start at lines 0, 1, 2, … so a press anywhere maps to a position.
pub(crate) fn term_view(cols: u16, rows: u16, history: u32, offset: u32) -> TermView {
    let mut v = TermView::default();
    v.grid.resize(cols, rows);
    v.history = history;
    v.viewport_offset = offset;
    v.row_starts = (0..u64::from(rows))
        .map(|line| Pos::new(ScreenView::Primary, line, 0))
        .collect();
    v
}

/// A full streamed update for terminal `term` at `seq`: a 4 by 2 screen
/// whose cells are all `$`.
pub(crate) fn update(term: u64, seq: u64) -> TermUpdate {
    let mut b = RowBuilder::new();
    b.push_cell('$', &[], Style::default());
    let first = b.finish(0);
    let second = b.finish(1);
    let mut u = TermUpdate::default();
    u.term = self::term(term);
    u.seq = seq;
    u.cols = 4;
    u.rows = 2;
    u.full = true;
    u.changed = vec![first, second];
    u.cursor = CursorView::default();
    u
}
