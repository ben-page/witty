//! The pointer routing's tests, through the real `ClientApp` (see
//! `test_support`).

use egui::{PointerButton, Rect, pos2};
use jetty_config::SettingValue;
use jetty_protocol::{
    ClientMsg, LayoutNode, MouseKind, MouseMode, OverviewRequest, SplitDir, TabId, TabView,
    TerminalId, WorkspaceView,
};

use super::panes::pane_lane;
use super::test_support::{FrameIn, split, tabs, term, term_view, with_scratch};
use super::{ClientApp, Dialog};
use crate::cell::Cell;
use crate::overview::overlay::OverviewState;
use crate::panes::panel_edge;
use crate::scrollbar::{Scrollback, target_offset, thumb};

/// Terminal 1 above terminal 2, with terminal 1's activity panel open (on
/// the default right side). Neither scrolls back nor reports the mouse.
fn stacked_with_panel() -> ClientApp {
    let mut app = ClientApp::for_test();
    app.show(split(SplitDir::Down, term(1), term(2)));
    app.add_term(term(1), term_view(80, 24, 0, 0));
    app.add_term(term(2), term_view(80, 24, 0, 0));
    app.open_panel(term(1));
    // A frame lays the window out (its chrome included), as positions are read from it; what
    // the first frame sends by itself is dropped.
    app.settle();
    app
}

/// The first separator's grab band.
fn grab(app: &ClientApp) -> Rect {
    let g = app.mirror.separators()[0].grab;
    Rect::from_min_size(pos2(g.x, g.y), egui::vec2(g.w, g.h))
}

/// `term`'s panel drag handle.
fn edge(app: &ClientApp, term: TerminalId) -> Rect {
    panel_edge(app.panel_rect(term), app.settings.get().activity_panel.side)
}

/// `term`'s scrollbar lane.
fn lane(app: &ClientApp, term: TerminalId) -> Rect {
    let (inner, outer) = app.pane_rects(term);
    pane_lane(inner, outer).expect("a lane")
}

/// What `term`'s bar shows as its screen is now.
fn scrollback_of(app: &ClientApp, term: TerminalId) -> Scrollback {
    let v = &app.mirror.term(term).expect("a screen");
    Scrollback {
        rows: v.grid.rows(),
        history: v.history,
        offset: v.viewport_offset,
    }
}

/// `term`'s thumb as its screen is now.
fn thumb_of(app: &ClientApp, term: TerminalId) -> Rect {
    thumb(lane(app, term), &scrollback_of(app, term)).expect("a thumb")
}

/// The offset a drag of `term`'s thumb, grabbed at its middle, asks for
/// with the pointer at `y`, as `term`'s screen is now.
fn drag_target(app: &ClientApp, term: TerminalId, y: f32) -> u32 {
    let grab_dy = thumb_of(app, term).height() / 2.0;
    target_offset(lane(app, term), &scrollback_of(app, term), grab_dy, y)
}

fn scroll_to_offset(offset: u32) -> ClientMsg {
    ClientMsg::ScrollToOffset {
        term: term(1),
        offset,
    }
}

fn is_mouse_press(m: &ClientMsg, to: TerminalId) -> bool {
    matches!(m, ClientMsg::Mouse { term, event } if *term == to && event.kind == MouseKind::Press)
}

#[test]
fn panel_edge_press_beats_the_separator_beside_it() {
    let mut app = stacked_with_panel();
    let sep = grab(&app);
    // The bottom of the panel's edge, inside the separator's grab band.
    let p = pos2(edge(&app, term(1)).center().x, sep.center().y - 1.0);
    assert!(edge(&app, term(1)).contains(p) && sep.contains(p));
    app.press_at(p);
    assert_eq!(app.pointer.panel_drag().map(|d| d.term), Some(term(1)));
    assert!(
        app.pointer.sep_drag().is_none(),
        "the separator took the press"
    );
}

#[test]
fn separator_press_beats_the_pane() {
    let mut app = stacked_with_panel();
    let sep = grab(&app);
    let p = pos2(400.0, sep.center().y - 1.0);
    assert!(app.pane_at(p).is_some());
    app.press_at(p);
    assert!(app.pointer.sep_drag().is_some());
    assert!(app.selection.current().is_none());
    assert_eq!(app.take_sent(), []);
}

#[test]
fn lane_press_beats_the_pane() {
    let mut app = stacked_with_panel();
    let mut v = term_view(80, 24, 100, 0);
    v.modes.mouse = MouseMode::Click;
    app.add_term(term(1), v);
    // The keyboard on pane 2: a press on pane 1's lane focuses it.
    app.mirror.focus(term(2));
    // What the frame sends by itself for the keyboard's move (focus reports) is dropped.
    app.settle();
    let lane = lane(&app, term(1));
    let thumb = thumb_of(&app, term(1));
    // Above the thumb: a page up, not a mouse report.
    app.press_at(pos2(lane.center().x, lane.top() + 2.0));
    // The frame reports the keyboard's move to the two programs (#437's ledger: a bare pointer
    // step sent no focus reports).
    assert_eq!(
        app.take_sent(),
        vec![
            ClientMsg::Focus { term: term(1) },
            ClientMsg::Scroll {
                term: term(1),
                delta: 24
            },
            ClientMsg::FocusReport {
                term: term(2),
                focused: false
            },
            ClientMsg::FocusReport {
                term: term(1),
                focused: true
            },
        ]
    );
    app.release_at(pos2(lane.center().x, lane.top() + 2.0));
    assert_eq!(app.take_sent(), []);
    // On the thumb: a drag, still no report and no selection.
    app.press_at(thumb.center());
    assert_eq!(app.pointer.scroll_drag().map(|d| d.term), Some(term(1)));
    assert_eq!(app.take_sent(), []);
    assert!(app.selection.current().is_none() && !app.pointer.holds_press());
}

#[test]
fn scratch_edge_beats_a_panel_edge_under_it() {
    let mut app = stacked_with_panel();
    app.show(with_scratch(
        split(SplitDir::Down, term(1), term(2)),
        term(9),
    ));
    app.add_term(term(9), term_view(80, 10, 0, 0));
    // Positions are read from the layout a frame draws.
    app.settle();
    let scratch = app
        .mirror
        .scratch_rect()
        .expect("the scratch terminal is shown");
    let p = pos2(edge(&app, term(1)).center().x, scratch.bottom() - 1.0);
    assert!(edge(&app, term(1)).contains(p));
    app.press_at(p);
    assert!(app.pointer.edge_drag().is_some());
    assert!(app.pointer.panel_drag().is_none());
}

#[test]
fn panel_edge_press_inside_the_scratch_terminal_goes_to_the_scratch_terminal() {
    let mut app = stacked_with_panel();
    app.show(with_scratch(
        split(SplitDir::Down, term(1), term(2)),
        term(9),
    ));
    app.add_term(term(9), term_view(80, 10, 0, 0));
    // Positions are read from the layout a frame draws.
    app.settle();
    // The keyboard back on the panes: only the press can give it to the
    // scratch terminal.
    app.scratch.has_keyboard = false;
    let scratch = app
        .mirror
        .scratch_rect()
        .expect("the scratch terminal is shown");
    let p = pos2(edge(&app, term(1)).center().x, scratch.center().y);
    assert!(edge(&app, term(1)).contains(p));
    app.press_at(p);
    assert!(app.pointer.panel_drag().is_none(), "a panel drag started");
    assert!(
        app.scratch.has_keyboard,
        "the scratch terminal did not get the keys"
    );
    assert_eq!(app.pointer.selection_drag(), Some(term(9)));
    assert_eq!(app.selection.current().map(|s| s.term), Some(term(9)));
}

#[test]
fn lane_press_without_scrollback_reaches_the_program() {
    let mut app = stacked_with_panel();
    let p = lane(&app, term(1)).center();
    // No reporting: a selection starts.
    app.press_at(p);
    assert_eq!(app.pointer.selection_drag(), Some(term(1)));
    app.release_at(p);
    // Reporting: the program gets the press.
    let mut v = term_view(80, 24, 0, 0);
    v.modes.mouse = MouseMode::Click;
    app.add_term(term(1), v);
    app.take_sent();
    app.press_at(p);
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_press(m, term(1))), "{sent:?}");
    assert!(app.pointer.scroll_drag().is_none());
}

#[test]
fn a_middle_press_on_the_lane_is_not_swallowed() {
    let mut app = stacked_with_panel();
    let mut v = term_view(80, 24, 100, 0);
    v.modes.mouse = MouseMode::Click;
    app.add_term(term(1), v);
    app.take_sent();
    app.press_button(lane(&app, term(1)).center(), egui::PointerButton::Middle);
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_press(m, term(1))), "{sent:?}");
    assert!(app.pointer.scroll_drag().is_none());
}

#[test]
fn lane_press_on_the_alternate_screen_reaches_the_program() {
    let mut app = stacked_with_panel();
    let mut v = term_view(80, 24, 100, 0);
    v.modes.alt_screen = true;
    v.modes.mouse = MouseMode::Click;
    app.add_term(term(1), v);
    app.press_at(lane(&app, term(1)).center());
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_press(m, term(1))), "{sent:?}");
    assert!(!sent.iter().any(|m| matches!(m, ClientMsg::Scroll { .. })));
    assert!(app.pointer.scroll_drag().is_none());
}

#[test]
fn panel_drag_saves_its_width_once_on_release() {
    let mut app = stacked_with_panel();
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(700.0, e.center().y));
    app.move_to(pos2(650.0, e.center().y));
    assert_eq!(app.settings.get().activity_panel.width_px, 550.0);
    assert_eq!(app.take_saved(), [], "saved during the drag");
    app.release_at(pos2(650.0, e.center().y));
    assert!(app.pointer.panel_drag().is_none());
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(550.0)
        )]
    );
    // Over: moving changes nothing more.
    app.move_to(pos2(500.0, e.center().y));
    assert_eq!(app.settings.get().activity_panel.width_px, 550.0);
    assert_eq!(app.take_saved(), []);
}

#[test]
fn panel_drag_back_to_its_start_saves_nothing() {
    let mut app = stacked_with_panel();
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.release_at(e.center());
    assert!(app.pointer.panel_drag().is_none());
    app.press_at(e.center());
    assert_eq!(
        app.pointer.panel_drag().map(|d| d.term),
        Some(term(1)),
        "the press took the panel's edge"
    );
    app.move_to(pos2(700.0, e.center().y));
    app.move_to(e.center());
    app.release_at(e.center());
    assert_eq!(app.take_saved(), []);
}

#[test]
fn scroll_drag_ends_on_release() {
    let mut app = stacked_with_panel();
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    app.take_sent();
    let up = t.center() - egui::vec2(0.0, 100.0);
    let target = drag_target(&app, term(1), up.y);
    assert!(target > 0, "{target}");
    app.move_to(up);
    assert_eq!(app.take_sent(), vec![scroll_to_offset(target)]);
    app.release_at(t.center());
    assert!(app.pointer.scroll_drag().is_none());
    app.move_to(t.center() - egui::vec2(0.0, 200.0));
    assert_eq!(app.take_sent(), []);
}

/// Today's behaviour, pinned (a likely bug, #150): a focus
/// loss ends every drag but the selection's, so after the window comes back
/// with the button up, a move with no button held still extends the
/// selection, and a press on a separator starts a second drag beside it.
#[test]
fn after_a_focus_loss_mid_selection_a_move_with_no_button_extends_it() {
    let mut app = stacked_with_panel();
    let p = app.pane_rects(term(2)).0.center();
    app.press_at(p);
    app.move_to(p - egui::vec2(40.0, 0.0));
    let before = app.selection.current().expect("a selection").range();
    app.frame(FrameIn::new(vec![egui::Event::WindowFocused(false)]));
    // The release happened elsewhere; the window finds the button up.
    app.lose_release(p);
    app.frame(FrameIn::idle());
    assert_eq!(
        app.pointer.selection_drag(),
        Some(term(2)),
        "the drag ended"
    );
    app.move_to(p - egui::vec2(120.0, 0.0));
    let after = app.selection.current().expect("a selection").range();
    assert!(after.start < before.start, "{before:?} -> {after:?}");
    // A second drag starts beside it.
    app.press_at(grab(&app).center());
    assert!(app.pointer.sep_drag().is_some());
    assert_eq!(app.pointer.selection_drag(), Some(term(2)));
}

/// Starts each drag with its own press, then `open` (a dialog or the
/// Overview) shows: the next frame's `pointer` ends the drag, a changed
/// panel width is saved once, and after `close` moving drags nothing.
fn drags_end_when(open: fn(&mut ClientApp), close: fn(&mut ClientApp)) {
    let mut app = stacked_with_panel();
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(650.0, e.center().y));
    open(&mut app);
    app.frame(FrameIn::idle());
    assert!(app.pointer.panel_drag().is_none(), "the panel drag goes on");
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(550.0)
        )]
    );
    close(&mut app);
    // The first frame after the close (#503).
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    assert!(app.pointer.scroll_drag().is_some());
    app.take_sent();
    open(&mut app);
    app.frame(FrameIn::idle());
    assert!(
        app.pointer.scroll_drag().is_none(),
        "the thumb drag goes on"
    );
    close(&mut app);
    // What the frames send by themselves (the Overview's subscription) is dropped.
    app.settle();
    app.move_to(t.center() - egui::vec2(0.0, 100.0));
    assert_eq!(app.take_sent(), []);
    assert_eq!(app.settings.get().activity_panel.width_px, 550.0);
    assert_eq!(app.take_saved(), []);
}

/// `ws` with a second tab, the active one, showing only terminal 3.
fn on_other_tab(mut ws: WorkspaceView) -> WorkspaceView {
    let mut tab = TabView::default();
    tab.layout.nodes = [LayoutNode::Leaf(term(3))].into();
    tab.focused = term(3);
    ws.tabs.try_push(tab).expect("within the cap");
    ws.active_tab = 1;
    ws
}

/// `ws` plus a second tab (id 7) split in two at the same node index as the
/// first tab's split, shown as the active tab.
fn on_other_split_tab(mut ws: WorkspaceView) -> WorkspaceView {
    let mut tab = split(SplitDir::Down, term(3), term(4)).tabs.remove(0);
    tab.id = TabId::from(7);
    ws.tabs.try_push(tab).expect("within the cap");
    ws.active_tab = 1;
    ws
}

/// The ratio of the split at node 0 of tab `i`.
fn ratio_of(app: &ClientApp, i: usize) -> f32 {
    match app.mirror.workspace().expect("a workspace").tabs[i]
        .layout
        .nodes[0]
    {
        LayoutNode::Split { ratio, .. } => ratio,
        LayoutNode::Leaf(_) => panic!("node 0 is not a split"),
    }
}

/// A separator held while its tab leaves the screen (`leave` shows the
/// other split tab, or only it): the drag ends at the next move, its last
/// ratio goes to its own tab once, and the other tab's split stays put.
fn sep_drag_loses_its_tab(leave: fn(&mut ClientApp), other: usize) {
    let mut app = stacked_with_panel();
    let g = grab(&app).center();
    app.press_at(g);
    app.move_to(pos2(g.x, g.y + 100.0));
    let dragged = ratio_of(&app, 0);
    assert!(dragged > 0.5, "the drag moved the split: {dragged}");
    app.take_sent();
    leave(&mut app);
    // What the frame sends by itself for the tab change (focus reports, the panes' sizes) is
    // dropped; a frame with no move leaves the drag alone.
    app.settle();
    app.move_to(pos2(g.x, g.y - 100.0));
    assert!(
        app.pointer.sep_drag().is_none(),
        "the separator drag goes on"
    );
    assert_eq!(ratio_of(&app, other), 0.5, "the other tab's split moved");
    let sent = app.take_sent();
    assert!(
        matches!(sent.as_slice(), [ClientMsg::SetRatio { tab, ratio, .. }]
            if *tab == TabId::from(0) && (*ratio - dragged).abs() < 1e-4),
        "{sent:?}"
    );
    // Back on the first tab before the release: the drag does not resume.
    let mut ws = app.mirror.workspace().cloned().expect("a workspace");
    ws.active_tab = 0;
    app.show(ws);
    app.move_to(pos2(g.x, g.y - 100.0));
    assert_eq!(ratio_of(&app, 0), dragged, "the drag resumed");
    app.release_at(g);
    // A move over a pane asks about its link; no ratio goes again.
    let sent = app.take_sent();
    assert!(
        !sent.iter().any(|m| matches!(m, ClientMsg::SetRatio { .. })),
        "sent twice: {sent:?}"
    );
}

#[test]
fn separator_drag_ends_when_the_tab_changes() {
    sep_drag_loses_its_tab(
        |app| {
            let ws = on_other_split_tab(app.mirror.workspace().cloned().expect("a workspace"));
            app.show(ws);
        },
        1,
    );
}

#[test]
fn separator_drag_ends_when_its_tab_closes() {
    let mut app = stacked_with_panel();
    let g = grab(&app).center();
    app.press_at(g);
    app.move_to(pos2(g.x, g.y + 100.0));
    let dragged = ratio_of(&app, 0);
    app.take_sent();
    // The first tab closes; the other one, split at the same node, remains.
    let mut ws = on_other_split_tab(app.mirror.workspace().cloned().expect("a workspace"));
    ws.tabs.remove(0);
    ws.active_tab = 0;
    app.show(ws);
    // What the frame sends by itself for the tab change (focus reports, the panes' sizes) is
    // dropped; a frame with no move leaves the drag alone.
    app.settle();
    app.move_to(pos2(g.x, g.y - 100.0));
    assert!(
        app.pointer.sep_drag().is_none(),
        "the separator drag goes on"
    );
    assert_eq!(ratio_of(&app, 0), 0.5, "the other tab's split moved");
    let sent = app.take_sent();
    assert!(
        matches!(sent.as_slice(), [ClientMsg::SetRatio { tab, ratio, .. }]
            if *tab == TabId::from(0) && (*ratio - dragged).abs() < 1e-4),
        "{sent:?}"
    );
}

/// Terminal 2 reports mouse motion: a move over it is sent when nothing
/// swallows it.
fn terminal_2_reports(app: &mut ClientApp) {
    for n in [2, 3] {
        let mut v = term_view(80, 24, 0, 0);
        v.modes.mouse = MouseMode::Motion;
        app.add_term(term(n), v);
    }
}

fn is_mouse_move(m: &ClientMsg, to: TerminalId) -> bool {
    matches!(m, ClientMsg::Mouse { term, event } if *term == to && event.kind == MouseKind::Move)
}

/// A panel drag whose terminal leaves the layout (closed, or another tab
/// shown) ends at the next move, which routes normally, and saves the
/// changed width once.
fn panel_drag_loses_its_terminal(leave: fn(&mut ClientApp) -> TerminalId) {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(650.0, e.center().y));
    assert_eq!(app.take_saved(), []);
    let shown = leave(&mut app);
    let over_2 = app.pane_rects(shown).0.center();
    app.take_sent();
    app.move_to(over_2);
    assert!(app.pointer.panel_drag().is_none(), "the panel drag goes on");
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_move(m, shown)), "{sent:?}");
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(550.0)
        )]
    );
    app.release_at(over_2);
    assert_eq!(app.take_saved(), [], "saved twice");
}

#[test]
fn panel_drag_ends_when_its_terminal_closes() {
    panel_drag_loses_its_terminal(|app| {
        // Terminal 1 closed: terminal 2 alone.
        let mut ws = WorkspaceView::default();
        let mut tab = TabView::default();
        tab.layout.nodes = [LayoutNode::Leaf(term(2))].into();
        tab.focused = term(2);
        ws.tabs.try_push(tab).expect("within the cap");
        app.show(ws);
        term(2)
    });
}

#[test]
fn panel_drag_ends_when_the_tab_changes() {
    panel_drag_loses_its_terminal(|app| {
        let ws = on_other_tab(app.mirror.workspace().cloned().expect("a workspace"));
        app.show(ws);
        term(3)
    });
}

/// A thumb drag whose terminal leaves the layout ends at the next move.
fn thumb_drag_loses_its_terminal(leave: fn(&mut ClientApp) -> TerminalId) {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    assert!(app.pointer.scroll_drag().is_some());
    let shown = leave(&mut app);
    let over_2 = app.pane_rects(shown).0.center();
    app.take_sent();
    app.move_to(over_2);
    assert!(
        app.pointer.scroll_drag().is_none(),
        "the thumb drag goes on"
    );
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_move(m, shown)), "{sent:?}");
}

#[test]
fn thumb_drag_ends_when_its_terminal_closes() {
    thumb_drag_loses_its_terminal(|app| {
        let mut ws = WorkspaceView::default();
        let mut tab = TabView::default();
        tab.layout.nodes = [LayoutNode::Leaf(term(2))].into();
        tab.focused = term(2);
        ws.tabs.try_push(tab).expect("within the cap");
        app.show(ws);
        term(2)
    });
}

#[test]
fn thumb_drag_ends_when_the_tab_changes() {
    thumb_drag_loses_its_terminal(|app| {
        let ws = on_other_tab(app.mirror.workspace().cloned().expect("a workspace"));
        app.show(ws);
        term(3)
    });
}

#[test]
fn a_lost_release_ends_the_separator_drag_like_its_release() {
    let mut app = stacked_with_panel();
    let g = grab(&app);
    app.press_at(g.center());
    app.move_to(g.center() + egui::vec2(0.0, 40.0));
    assert_eq!(app.take_sent(), []);
    app.lose_release(g.center());
    app.frame(FrameIn::idle());
    assert!(
        app.pointer.sep_drag().is_none(),
        "the separator drag goes on"
    );
    let sent = app.take_sent();
    // The frame first lays the panes out at the dragged ratio and sends their new sizes (#437's
    // ledger: a bare pointer step sent no sizes).
    assert!(
        matches!(
            sent.as_slice(),
            [ClientMsg::Resize { term: a, .. }, ClientMsg::Resize { term: b, .. }, ClientMsg::SetRatio { .. }]
                if *a == term(1) && *b == term(2)
        ),
        "{sent:?}"
    );
    app.move_to(g.center() + egui::vec2(0.0, 80.0));
    // The drag is over: the move only asks about the link under the pointer.
    let sent = app.take_sent();
    assert!(
        matches!(sent.as_slice(), [ClientMsg::LinkAt { .. }]),
        "{sent:?}"
    );
}

#[test]
fn a_lost_release_ends_the_scratch_edge_drag() {
    let mut app = stacked_with_panel();
    app.show(with_scratch(
        split(SplitDir::Down, term(1), term(2)),
        term(9),
    ));
    app.add_term(term(9), term_view(80, 10, 0, 0));
    // Positions are read from the layout a frame draws.
    app.settle();
    let scratch = app
        .mirror
        .scratch_rect()
        .expect("the scratch terminal is shown");
    let p = pos2(10.0, scratch.bottom() - 1.0);
    app.press_at(p);
    assert!(app.pointer.edge_drag().is_some());
    app.lose_release(p);
    app.frame(FrameIn::idle());
    assert!(app.pointer.edge_drag().is_none(), "the edge drag goes on");
}

#[test]
fn a_lost_release_ends_the_panel_drag_and_saves_once() {
    let mut app = stacked_with_panel();
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(650.0, e.center().y));
    app.lose_release(pos2(650.0, e.center().y));
    // The frame that delivers the late release also saves once.
    app.frame(FrameIn::idle());
    assert!(app.pointer.panel_drag().is_none(), "the panel drag goes on");
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(550.0)
        )]
    );
    app.release_at(pos2(650.0, e.center().y));
    app.move_to(pos2(500.0, e.center().y));
    assert_eq!(app.settings.get().activity_panel.width_px, 550.0);
    assert_eq!(app.take_saved(), [], "saved twice");
}

#[test]
fn a_lost_release_ends_the_thumb_drag() {
    let mut app = stacked_with_panel();
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    assert!(
        app.pointer.scroll_drag().is_some(),
        "the press took the thumb"
    );
    app.lose_release(t.center());
    app.frame(FrameIn::idle());
    assert!(
        app.pointer.scroll_drag().is_none(),
        "the thumb drag goes on"
    );
    app.take_sent();
    app.move_to(t.center() - egui::vec2(0.0, 100.0));
    assert_eq!(app.take_sent(), []);
}

#[test]
fn a_release_in_the_frame_egui_sees_it_saves_once() {
    let mut app = stacked_with_panel();
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(650.0, e.center().y));
    app.release_at(pos2(650.0, e.center().y));
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(550.0)
        )]
    );
}

#[test]
fn losing_focus_ends_a_panel_drag_and_saves_once() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(650.0, e.center().y));
    assert_eq!(app.take_saved(), []);
    app.frame(FrameIn::new(vec![egui::Event::WindowFocused(false)]));
    assert!(app.pointer.panel_drag().is_none(), "the panel drag goes on");
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(550.0)
        )]
    );
    app.take_sent();
    let over_2 = app.pane_rects(term(2)).0.center();
    app.move_to(over_2);
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_move(m, term(2))), "{sent:?}");
    assert_eq!(app.take_saved(), [], "saved twice");
}

#[test]
fn losing_focus_ends_a_thumb_drag() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    assert!(app.pointer.scroll_drag().is_some());
    app.frame(FrameIn::new(vec![egui::Event::WindowFocused(false)]));
    assert!(
        app.pointer.scroll_drag().is_none(),
        "the thumb drag goes on"
    );
    app.take_sent();
    app.move_to(app.pane_rects(term(2)).0.center());
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| is_mouse_move(m, term(2))), "{sent:?}");
}

#[test]
fn a_move_in_the_frame_of_the_release_still_drags_the_panel() {
    let mut app = stacked_with_panel();
    let e = edge(&app, term(1));
    app.press_at(e.center());
    app.move_to(pos2(650.0, e.center().y));
    let end = pos2(600.0, e.center().y);
    app.frame(FrameIn::new(vec![
        egui::Event::PointerMoved(end),
        crate::test_events::primary(end, false),
    ]));
    assert_eq!(
        app.take_saved(),
        vec![ClientApp::catalogue_edit(
            "activity_panel.width_px",
            &SettingValue::Float(600.0)
        )]
    );
}

#[test]
fn a_move_in_the_frame_of_the_release_still_drags_the_separator() {
    let mut app = stacked_with_panel();
    let g = grab(&app);
    app.press_at(g.center());
    app.move_to(g.center() + egui::vec2(0.0, 20.0));
    let end = g.center() + egui::vec2(0.0, 40.0);
    app.frame(FrameIn::new(vec![
        egui::Event::PointerMoved(end),
        crate::test_events::primary(end, false),
    ]));
    let sent = app.take_sent();
    let expected = crate::panes::drag_ratio(&app.mirror.separators()[0], (end.x, end.y));
    // The frame first lays the panes out at the ratio of the last move and sends their new sizes
    // (#437's ledger: a bare pointer step sent no sizes).
    assert!(
        matches!(
            sent.as_slice(),
            [ClientMsg::Resize { term: a, .. }, ClientMsg::Resize { term: b, .. }, ClientMsg::SetRatio { ratio, .. }]
                if *a == term(1) && *b == term(2) && (*ratio - expected).abs() < 1e-4
        ),
        "{sent:?} expected {expected}"
    );
}

#[test]
fn a_move_in_the_frame_of_the_release_still_drags_the_thumb() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    app.take_sent();
    let end = t.center() - egui::vec2(0.0, 100.0);
    let target = drag_target(&app, term(1), end.y);
    assert!(target > 0, "{target}");
    app.frame(FrameIn::new(vec![
        egui::Event::PointerMoved(end),
        crate::test_events::primary(end, false),
    ]));
    assert_eq!(app.take_sent(), vec![scroll_to_offset(target)]);
}

#[test]
fn thumb_drag_sends_an_absolute_offset_only_when_it_changes() {
    let mut app = stacked_with_panel();
    app.add_term(term(1), term_view(80, 24, 100, 0));
    // The keyboard on pane 2: a press on pane 1's thumb focuses it.
    app.mirror.focus(term(2));
    // What the frame sends by itself for the keyboard's move (focus reports) is dropped.
    app.settle();
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    // The frame reports the keyboard's move to the two programs (#437's ledger: a bare pointer
    // step sent no focus reports).
    assert_eq!(
        app.take_sent(),
        vec![
            ClientMsg::Focus { term: term(1) },
            ClientMsg::FocusReport {
                term: term(2),
                focused: false
            },
            ClientMsg::FocusReport {
                term: term(1),
                focused: true
            },
        ],
        "a press on the thumb focuses and scrolls nothing"
    );
    // A still pointer sends nothing.
    app.move_to(t.center());
    assert_eq!(app.take_sent(), []);
    let up = t.center() - egui::vec2(0.0, 100.0);
    let first = drag_target(&app, term(1), up.y);
    assert!(first > 0, "{first}");
    app.move_to(up);
    assert_eq!(app.take_sent(), vec![scroll_to_offset(first)]);
    // A sideways move keeps the target: nothing is sent.
    app.move_to(up + egui::vec2(3.0, 0.0));
    assert_eq!(app.take_sent(), []);
    // Output streams in: the server's view holds more history and has
    // anchored to its text, further back. The same pointer height asks
    // for its own absolute offset, not a step from the last one.
    if let Some(v) = app.mirror.term_mut(term(1)) {
        v.history = 400;
        v.viewport_offset = first + 300;
    }
    // The grab is where the press caught the thumb, before it shrank.
    let grab_dy = t.height() / 2.0;
    let streamed = target_offset(
        lane(&app, term(1)),
        &scrollback_of(&app, term(1)),
        grab_dy,
        up.y,
    );
    assert_ne!(streamed, first);
    app.move_to(up);
    assert_eq!(app.take_sent(), vec![scroll_to_offset(streamed)]);
    // Past the bottom: offset 0, the live screen.
    app.move_to(pos2(up.x, 5000.0));
    assert_eq!(app.take_sent(), vec![scroll_to_offset(0)]);
}

#[test]
fn drags_end_when_a_dialog_opens() {
    drags_end_when(
        |app| {
            assert!(app.open_dialog(Dialog::About));
        },
        ClientApp::close_dialog,
    );
}

#[test]
fn drags_end_when_the_overview_opens() {
    drags_end_when(
        |app| {
            let ov = OverviewState::new(
                OverviewRequest::Show,
                None,
                &app.bindings,
                true,
                app.overview_list.clone(),
            );
            app.overview = Some(ov);
        },
        |app| app.overview = None,
    );
}

// --- The first frame after a dialog closes (#503) ---
//
// egui still finds the closed dialog's layer there; a press reaches what is under it now. Each
// test closes the dialog both ways: between frames, and by its own button in a frame of its own.

#[test]
fn a_thumb_pressed_in_the_first_frame_after_a_dialog_closes_drags() {
    for by_button in [false, true] {
        let mut app = stacked_with_panel();
        app.add_term(term(1), term_view(80, 24, 100, 0));
        app.settle();
        let t = thumb_of(&app, term(1));
        app.close_a_dialog_over(t.center(), by_button);
        app.press_at(t.center());
        assert!(
            app.pointer.scroll_drag().is_some(),
            "the thumb took no press (closed by its button: {by_button})"
        );
        let up = t.center() - egui::vec2(0.0, 100.0);
        let target = drag_target(&app, term(1), up.y);
        app.move_to(up);
        assert!(
            app.take_sent().contains(&scroll_to_offset(target)),
            "the drag scrolled (closed by its button: {by_button})"
        );
    }
}

#[test]
fn a_pane_pressed_in_the_first_frame_after_a_dialog_closes_takes_the_keyboard() {
    for by_button in [false, true] {
        let mut app = stacked_with_panel();
        app.mirror.focus(term(2));
        app.settle();
        let p = app.pane_rects(term(1)).0.center();
        app.close_a_dialog_over(p, by_button);
        app.press_at(p);
        let sent = app.take_sent();
        assert!(
            sent.contains(&ClientMsg::Focus { term: term(1) }),
            "closed by its button: {by_button}: {sent:?}"
        );
    }
}

#[test]
fn a_pane_pressed_where_the_palette_was_in_the_first_frame_after_it_closes_takes_the_keyboard() {
    let mut app = stacked_with_panel();
    app.mirror.focus(term(2));
    app.settle();
    app.run(crate::command::Command::OpenPalette);
    assert!(app.dialog.is_open());
    app.show_dialog(super::test_support::AREA, 3, Vec::new());
    let id = crate::palette::modal_id();
    let p = app
        .ctx
        .memory(|m| m.area_rect(id))
        .expect("the palette is shown")
        .center();
    assert_eq!(app.pane_at(p).map(|(t, _)| t), Some(term(1)));
    app.close_dialog();
    assert_eq!(app.ctx.layer_id_at(p).map(|l| l.id), Some(id));
    app.take_sent();
    app.press_at(p);
    let sent = app.take_sent();
    assert!(
        sent.contains(&ClientMsg::Focus { term: term(1) }),
        "{sent:?}"
    );
}

#[test]
fn a_separator_pressed_in_the_first_frame_after_a_dialog_closes_drags() {
    for by_button in [false, true] {
        let mut app = stacked_with_panel();
        let g = grab(&app).center();
        app.close_a_dialog_over(g, by_button);
        app.press_at(g);
        assert!(
            app.pointer.sep_drag().is_some(),
            "the separator took no press (closed by its button: {by_button})"
        );
    }
}

#[test]
fn a_thumb_drag_ends_when_its_bar_goes_away() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let t = thumb_of(&app, term(1));
    app.press_at(t.center());
    assert!(app.pointer.scroll_drag().is_some());
    // The program enters the alternate screen and asks for mouse reports.
    if let Some(v) = app.mirror.term_mut(term(1)) {
        v.modes.alt_screen = true;
        v.modes.mouse = MouseMode::Click;
    }
    app.take_sent();
    let over_1 = app.pane_rects(term(1)).0.center();
    app.move_to(over_1);
    assert!(
        app.pointer.scroll_drag().is_none(),
        "the drag outlived its bar"
    );
    let sent = app.take_sent();
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ClientMsg::ScrollToOffset { .. })),
        "{sent:?}"
    );
    // History cleared mid-drag ends it too.
    app.add_term(term(1), term_view(80, 24, 100, 0));
    app.press_at(thumb_of(&app, term(1)).center());
    assert!(app.pointer.scroll_drag().is_some());
    if let Some(v) = app.mirror.term_mut(term(1)) {
        v.history = 0;
    }
    app.take_sent();
    app.move_to(over_1);
    assert!(
        app.pointer.scroll_drag().is_none(),
        "the drag outlived its history"
    );
    assert_eq!(app.take_sent(), []);
}

#[test]
fn a_middle_click_paste_on_the_lane_pastes() {
    let mut app = stacked_with_panel();
    app.add_term(term(1), term_view(80, 24, 100, 0));
    let p = lane(&app, term(1)).center();
    app.press_button(p, egui::PointerButton::Middle);
    app.frame(FrameIn::new(vec![egui::Event::MiddleClickPaste {
        pos: p,
        text: "hi".to_owned(),
    }]));
    let sent = app.take_sent();
    assert!(
        sent.contains(&ClientMsg::Paste {
            term: term(1),
            text: jetty_protocol::WireText::try_new("hi".to_owned()).expect("within the cap")
        }),
        "{sent:?}"
    );
}

#[test]
fn a_triple_click_on_a_partly_evicted_line_starts_at_oldest() {
    use jetty_protocol::{Pos, PosRange, ScreenView};
    let mut app = stacked_with_panel();
    let oldest = Pos::new(ScreenView::Primary, 0, 40);
    let v = app.mirror.term_mut(term(1)).unwrap();
    v.row_starts[0] = oldest;
    v.oldest = oldest;
    // The first row, the partly evicted one.
    let p = app.pane_rects(term(1)).0.min + egui::vec2(2.0, 2.0);
    app.take_sent();
    for pressed in [true, false, true, false, true, false] {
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
    let kind = app.selection.current().map(|s| s.kind);
    assert_eq!(kind, Some(crate::selection::SelKind::Line));
    let ranges: Vec<PosRange> = app
        .take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::SelectRange { range, .. } => Some(range),
            _ => None,
        })
        .collect();
    assert_eq!(ranges.len(), 1);
    assert!(ranges[0].start >= oldest, "{:?}", ranges[0]);
}

/// The centre of terminal 1's cell (`col`, `row`).
fn cell_point(app: &ClientApp, col: u16, row: u16) -> egui::Pos2 {
    let (w, h) = super::test_support::CELL_PX;
    app.pane_rects(term(1)).0.min
        + egui::vec2((f32::from(col) + 0.5) * w, (f32::from(row) + 0.5) * h)
}

/// Double-clicks terminal 1's cell (`col`, 0) and leaves the button down:
/// the id of the word-span request it sent.
fn double_click_held(app: &mut ClientApp, col: u16) -> u32 {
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
fn word_span(request: u32, start: u32, end: u32) -> jetty_protocol::ServerMsg {
    use jetty_protocol::{Pos, PosRange, ScreenView};
    jetty_protocol::ServerMsg::Span {
        term: term(1),
        request,
        range: Some(PosRange::new(
            Pos::new(ScreenView::Primary, 0, start),
            Pos::new(ScreenView::Primary, 0, end),
        )),
    }
}

/// Terminal 1's selected span, as offsets on row 0.
fn selected_offsets(app: &ClientApp) -> (u32, u32) {
    let range = app.selection.current().expect("a selection").range();
    assert_eq!((range.start.line, range.end.line), (0, 0), "{range:?}");
    (range.start.offset, range.end.offset)
}

#[test]
fn a_drag_left_from_a_double_clicked_word_keeps_the_word() {
    let mut app = stacked_with_panel();
    // The word is columns 4 to 10; the double-click is on column 6.
    let request = double_click_held(&mut app, 6);
    app.deliver(word_span(request, 4, 10));
    assert_eq!(selected_offsets(&app), (4, 10), "the word");
    app.move_to(cell_point(&app, 1, 0));
    assert_eq!(
        selected_offsets(&app),
        (1, 10),
        "left: head to the word's end"
    );
    // Back across the word: the word's start to the head.
    app.move_to(cell_point(&app, 14, 0));
    assert_eq!(
        selected_offsets(&app),
        (4, 14),
        "right: word's start to head"
    );
    // Back inside the word: the word alone.
    app.move_to(cell_point(&app, 8, 0));
    assert_eq!(selected_offsets(&app), (4, 10), "inside: the word");
    app.move_to(cell_point(&app, 2, 0));
    assert_eq!(selected_offsets(&app), (2, 10), "left again");
}

#[test]
fn a_drag_before_the_word_span_arrives_keeps_the_word() {
    use jetty_protocol::{Pos, PosRange, ScreenView};
    let mut app = stacked_with_panel();
    let request = double_click_held(&mut app, 6);
    app.move_to(cell_point(&app, 1, 0));
    app.deliver(word_span(request, 4, 10));
    assert_eq!(selected_offsets(&app), (1, 10), "the drag's head kept");
    app.release_at(cell_point(&app, 1, 0));
    let ranges: Vec<PosRange> = app
        .take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::SelectRange { range, .. } => Some(range),
            _ => None,
        })
        .collect();
    let row0 = |offset| Pos::new(ScreenView::Primary, 0, offset);
    assert_eq!(
        ranges,
        vec![PosRange::new(row0(1), row0(10))],
        "offered once"
    );
}

#[test]
fn two_presses_on_one_spot_are_two_single_clicks() {
    let mut app = stacked_with_panel();
    let p = app.pane_rects(term(1)).0.center();
    for _ in 0..2 {
        app.press_at(p);
        let kind = app.selection.current().map(|s| s.kind);
        assert_eq!(kind, Some(crate::selection::SelKind::Cell));
        app.release_at(p);
    }
}

/// A mouse report: its terminal, kind, button and cell.
type Report = (TerminalId, MouseKind, u8, Cell);

/// The mouse reports in `sent`, in order.
fn reports(sent: &[ClientMsg]) -> Vec<Report> {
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
fn all_report(app: &mut ClientApp) {
    terminal_2_reports(app);
    let mut v = term_view(80, 24, 0, 0);
    v.modes.mouse = MouseMode::Motion;
    app.add_term(term(1), v);
}

/// Presses the primary button over terminal 2 and drags it to another
/// cell: the cell last reported for the press.
fn hold_over_2(app: &mut ClientApp) -> Cell {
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

#[test]
fn two_held_buttons_each_report_their_release() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let p = app.pane_rects(term(2)).0.center();
    app.press_at(p);
    app.press_button(p, PointerButton::Secondary);
    let pressed = reports(&app.take_sent());
    assert_eq!(pressed.len(), 2, "{pressed:?}");
    let cell = pressed[0].3;
    app.release_at(p);
    app.release_button(p, PointerButton::Secondary);
    assert_eq!(
        reports(&app.take_sent()),
        vec![
            (term(2), MouseKind::Release, 0, cell),
            (term(2), MouseKind::Release, 2, cell),
        ]
    );
}

#[test]
fn a_held_press_is_released_when_its_tab_is_left() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let last = hold_over_2(&mut app);
    let ws = on_other_tab(app.mirror.workspace().cloned().expect("a workspace"));
    app.show(ws);
    let over_3 = app.pane_rects(term(3)).0.center();
    app.move_to(over_3);
    let sent = reports(&app.take_sent());
    assert_eq!(
        sent.first(),
        Some(&(term(2), MouseKind::Release, 0, last)),
        "{sent:?}"
    );
    // The move itself is terminal 3's, with no button held.
    assert!(
        sent[1..]
            .iter()
            .all(|r| r.0 == term(3) && r.1 == MouseKind::Move && r.2 == 3),
        "{sent:?}"
    );
    // The real release comes later: nothing more is reported.
    app.release_at(over_3);
    assert_eq!(reports(&app.take_sent()), []);
}

/// On a grid much wider than it is tall, where a swapped row and column
/// would land on another cell, the cell under the pointer is the one
/// reported to the program and the one select mode's cursor moves onto.
#[test]
fn a_cell_is_row_then_column_everywhere() {
    use crate::key_mode::KeyMode;
    use crate::test_events::press;
    let cell = Cell { row: 4, col: 50 };
    let mut app = ClientApp::for_test();
    app.show(tabs(&[(1, 1)], 0));
    let mut v = term_view(100, 6, 0, 0);
    v.modes.mouse = MouseMode::Click;
    // One cell left of `cell`: select mode starts here and moves right.
    v.program_cursor.row = 4;
    v.program_cursor.col = 49;
    v.program_cursor.visible = true;
    app.add_term(term(1), v);
    app.mirror.focus(term(1));
    // Positions are read from the layout a frame draws.
    app.settle();
    let inner = app.pane_rects(term(1)).0;
    let at = pos2(
        inner.left() + f32::from(cell.col) * 8.0 + 4.0,
        inner.top() + f32::from(cell.row) * 16.0 + 8.0,
    );
    assert_eq!(app.cell(term(1), at), Some(cell));
    app.press_at(at);
    app.release_at(at);
    assert_eq!(
        reports(&app.take_sent()),
        [
            (term(1), MouseKind::Press, 0, cell),
            (term(1), MouseKind::Release, 0, cell),
        ]
    );
    app.enter_select_mode(term(1));
    app.frame(vec![press(egui::Key::ArrowRight)]);
    let KeyMode::Select(mode) = &app.mode else {
        panic!("select mode is on");
    };
    assert_eq!(Some(mode.cursor), app.pos_of(term(1), cell));
    let drawn = app.mirror.term(term(1)).expect("a screen").grid.cursor;
    assert_eq!(
        Cell {
            row: drawn.row,
            col: drawn.col
        },
        cell
    );
}

/// A press held over terminal 2 when `open` (a dialog or the Overview)
/// shows: the next frame releases it at its last cell; the real release
/// after `close` reports nothing more.
fn held_press_released_when(open: fn(&mut ClientApp), close: fn(&mut ClientApp)) {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let last = hold_over_2(&mut app);
    open(&mut app);
    app.frame(FrameIn::idle());
    assert_eq!(
        reports(&app.take_sent()),
        vec![(term(2), MouseKind::Release, 0, last)]
    );
    close(&mut app);
    app.release_at(app.pane_rects(term(2)).0.center());
    assert_eq!(reports(&app.take_sent()), []);
}

#[test]
fn a_held_press_is_released_when_a_dialog_opens() {
    held_press_released_when(
        |app| {
            assert!(app.open_dialog(Dialog::About));
        },
        ClientApp::close_dialog,
    );
}

#[test]
fn a_held_press_is_released_when_the_overview_opens() {
    held_press_released_when(
        |app| {
            let ov = OverviewState::new(
                OverviewRequest::Show,
                None,
                &app.bindings,
                true,
                app.overview_list.clone(),
            );
            app.overview = Some(ov);
        },
        |app| app.overview = None,
    );
}

#[test]
fn a_press_over_a_pane_reaches_no_terminal_while_the_overview_owns_input() {
    let mut app = stacked_with_panel();
    all_report(&mut app);
    app.mirror.focus(term(1));
    app.open_overview(OverviewRequest::Show);
    assert_eq!(app.input_owner(), crate::key_mode::InputOwner::Overview);
    let _ = app.take_sent();
    let over_2 = app.pane_rects(term(2)).0.center();
    // The press is over terminal 2 in the frame's layout: no tab bar or panel takes it.
    assert_eq!(app.pane_at(over_2).map(|(t, _)| t), Some(term(2)));
    app.press_at(over_2);
    app.move_to(over_2 + egui::vec2(30.0, 20.0));
    app.release_at(over_2);
    assert_eq!(reports(&app.take_sent()), [], "no report");
    assert_eq!(app.mirror.focused(), Some(term(1)), "no focus change");
    // Nor a selection, in a terminal that does not report.
    let mut v = term_view(80, 24, 0, 0);
    v.modes.mouse = MouseMode::Off;
    app.add_term(term(2), v);
    app.press_at(over_2);
    app.move_to(over_2 + egui::vec2(30.0, 20.0));
    assert!(app.selection.current().is_none(), "no selection");
    assert!(app.pointer.selection_drag().is_none());
}

#[test]
fn the_panes_are_covered_by_a_dialog_or_the_overview() {
    use super::pointer::covers_panes;
    use crate::key_mode::{InputOwner, Over};
    // Every owner: what the window draws over the panes covers them.
    let table = [
        (InputOwner::Dialog, true),
        (InputOwner::Menu(Over::Overview), true),
        (InputOwner::Overview, true),
        (InputOwner::Menu(Over::Panes), false),
        (InputOwner::Mode, false),
        (InputOwner::Ime(term(1)), false),
        (InputOwner::Terminal(term(1)), false),
        (InputOwner::Nobody, false),
    ];
    for (owner, covered) in table {
        assert_eq!(covers_panes(owner), covered, "{owner:?}");
    }
}

#[test]
fn pointer_input_under_menu_mode_over_the_overview_reaches_no_terminal() {
    use crate::key_mode::{InputOwner, Over};
    let mut app = stacked_with_panel();
    all_report(&mut app);
    app.mirror.focus(term(1));
    app.open_overview(OverviewRequest::Show);
    app.toggle_menu_mode();
    assert_eq!(app.input_owner(), InputOwner::Menu(Over::Overview));
    let _ = app.take_sent();
    let over_2 = app.pane_rects(term(2)).0.center();
    // Motion and the wheel leave menu mode on (only a press leaves it, in the key pass), so they
    // reach the pointer pass with menu mode over the Overview: the panes under the overlay are
    // covered there too (`covers_panes`), though egui finds their layer at `over_2`.
    app.frame(vec![
        egui::Event::PointerMoved(over_2),
        egui::Event::PointerMoved(over_2 + egui::vec2(30.0, 20.0)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 3.0),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        },
    ]);
    assert!(app.mode.menu().is_some(), "menu mode is still on");
    let sent = app.take_sent();
    assert_eq!(reports(&sent), [], "no motion or wheel report");
    let links: Vec<_> = sent
        .iter()
        .filter(|m| matches!(m, ClientMsg::LinkAt { .. }))
        .collect();
    assert_eq!(links, [] as [&ClientMsg; 0], "no link asked about");
    assert_eq!(app.mirror.focused(), Some(term(1)), "no focus change");
}

#[test]
fn a_press_over_a_pane_reaches_no_terminal_under_menu_mode_over_the_overview() {
    use crate::key_mode::{InputOwner, Over};
    let mut app = stacked_with_panel();
    all_report(&mut app);
    app.mirror.focus(term(1));
    app.open_overview(OverviewRequest::Show);
    app.toggle_menu_mode();
    assert_eq!(app.input_owner(), InputOwner::Menu(Over::Overview));
    let _ = app.take_sent();
    let over_2 = app.pane_rects(term(2)).0.center();
    app.press_at(over_2);
    // A press in a frame leaves menu mode (`menu_event`, in the key pass); the Overview still
    // covers the panes. Input that keeps menu mode on:
    // `pointer_input_under_menu_mode_over_the_overview_reaches_no_terminal`.
    assert_eq!(app.input_owner(), InputOwner::Overview);
    app.move_to(over_2 + egui::vec2(30.0, 20.0));
    app.release_at(over_2);
    assert_eq!(reports(&app.take_sent()), [], "no report");
    assert_eq!(app.mirror.focused(), Some(term(1)), "no focus change");
    // Nor a selection, in a terminal that does not report.
    let mut v = term_view(80, 24, 0, 0);
    v.modes.mouse = MouseMode::Off;
    app.add_term(term(2), v);
    app.press_at(over_2);
    app.move_to(over_2 + egui::vec2(30.0, 20.0));
    assert!(app.selection.current().is_none(), "no selection");
    assert!(app.pointer.selection_drag().is_none());
    app.release_at(over_2);

    // A press in a whole frame also leaves menu mode (`menu_event`, in the
    // key pass): the pointer pass after it still finds the panes covered.
    all_report(&mut app);
    // Menu mode again: the first press above left it.
    app.toggle_menu_mode();
    assert!(app.mode.menu().is_some(), "menu mode is on");
    let _ = app.take_sent();
    app.frame(vec![
        egui::Event::PointerMoved(over_2),
        crate::test_events::primary(over_2, true),
    ]);
    assert!(app.mode.menu().is_none(), "the press left menu mode");
    assert_eq!(app.input_owner(), InputOwner::Overview);
    assert_eq!(
        reports(&app.take_sent()),
        [],
        "the press reached no terminal"
    );
    assert_eq!(app.mirror.focused(), Some(term(1)), "no focus change");
}

#[test]
fn a_held_press_whose_release_is_lost_is_released_at_its_last_cell() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let last = hold_over_2(&mut app);
    // egui saw the release somewhere else; this frame finds the button up.
    app.lose_release(app.pane_rects(term(1)).0.center());
    app.frame(FrameIn::idle());
    assert_eq!(
        reports(&app.take_sent()),
        vec![(term(2), MouseKind::Release, 0, last)]
    );
}

#[test]
fn a_held_press_is_released_when_focus_is_lost() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let last = hold_over_2(&mut app);
    app.frame(FrameIn::new(vec![egui::Event::WindowFocused(false)]));
    assert_eq!(
        reports(&app.take_sent()),
        vec![(term(2), MouseKind::Release, 0, last)]
    );
    // The release the window gets later reports nothing more.
    app.release_at(app.pane_rects(term(2)).0.center());
    assert_eq!(reports(&app.take_sent()), []);
}

#[test]
fn held_presses_in_two_terminals_are_released_each_at_its_last_cell() {
    let mut app = stacked_with_panel();
    all_report(&mut app);
    let over_1 = app.pane_rects(term(1)).0.center();
    app.press_button(over_1, PointerButton::Secondary);
    let pressed = reports(&app.take_sent());
    let &[(_, MouseKind::Press, 2, at_1)] = pressed.as_slice() else {
        panic!("{pressed:?}");
    };
    // The drag over terminal 2 moves only the left press's cell.
    let last_2 = hold_over_2(&mut app);
    let ws = on_other_tab(app.mirror.workspace().cloned().expect("a workspace"));
    app.show(ws);
    app.frame(FrameIn::idle());
    assert_eq!(
        reports(&app.take_sent()),
        vec![
            (term(2), MouseKind::Release, 0, last_2),
            (term(1), MouseKind::Release, 2, at_1),
        ]
    );
}

#[test]
fn a_held_button_pressed_again_after_a_lost_release_is_held_once() {
    let mut app = stacked_with_panel();
    terminal_2_reports(&mut app);
    let (inner, _) = app.pane_rects(term(2));
    let (p1, p2) = (inner.center(), inner.center() + egui::vec2(40.0, 30.0));
    app.press_at(p1);
    app.lose_release(p1);
    app.press_at(p2);
    let sent = reports(&app.take_sent());
    let &[
        (_, MouseKind::Press, 0, c1),
        (_, MouseKind::Release, 0, r1),
        (_, MouseKind::Press, 0, c2),
    ] = sent.as_slice()
    else {
        panic!("each press gets its release: {sent:?}");
    };
    assert_eq!(r1, c1);
    assert!(sent.iter().all(|r| r.0 == term(2)), "{sent:?}");
    // One release for the second press, and nothing stays held.
    app.release_at(p2);
    assert_eq!(
        reports(&app.take_sent()),
        vec![(term(2), MouseKind::Release, 0, c2)]
    );
    app.move_to(p1);
    let moved = reports(&app.take_sent());
    assert!(
        moved.iter().all(|r| r.2 == 3),
        "a button stays held: {moved:?}"
    );
}

#[test]
fn a_held_press_released_over_another_pane_goes_to_its_terminal() {
    let mut app = stacked_with_panel();
    all_report(&mut app);
    app.press_at(app.pane_rects(term(2)).0.center());
    app.take_sent();
    // Terminal 1 is above terminal 2: the release is at terminal 2's top row.
    app.release_at(app.pane_rects(term(1)).0.center());
    let sent = reports(&app.take_sent());
    assert!(
        matches!(sent.as_slice(), [(t, MouseKind::Release, 0, Cell { row: 0, .. })] if *t == term(2)),
        "{sent:?}"
    );
}

#[test]
fn a_held_press_whose_terminal_closes_is_forgotten() {
    let mut app = stacked_with_panel();
    all_report(&mut app);
    hold_over_2(&mut app);
    // Terminal 2 closed: terminal 1 alone.
    app.mirror.remove_term(term(2));
    let mut ws = WorkspaceView::default();
    let mut tab = TabView::default();
    tab.layout.nodes = [LayoutNode::Leaf(term(1))].into();
    tab.focused = term(1);
    ws.tabs.try_push(tab).expect("within the cap");
    app.show(ws);
    let over_1 = app.pane_rects(term(1)).0.center();
    app.move_to(over_1);
    // Nothing for the closed terminal; the move is terminal 1's, no button held.
    let sent = reports(&app.take_sent());
    assert!(
        matches!(sent.as_slice(), [(t, MouseKind::Move, 3, _)] if *t == term(1)),
        "{sent:?}"
    );
    app.release_at(over_1);
    assert_eq!(reports(&app.take_sent()), []);
}

#[test]
fn ctrl_alt_drag_selects_a_block_and_copies_it_as_one() {
    use crate::selection::SelKind;
    use jetty_protocol::{Pos, PosRange, ScreenView};
    let mut app = stacked_with_panel();
    let inner = app.pane_rects(term(1)).0;
    // The cell (col, row) of terminal 1 at `CELL_PX` (8 × 16 points).
    let at = |col: f32, row: f32| {
        pos2(
            inner.left() + col * 8.0 + 4.0,
            inner.top() + row * 16.0 + 8.0,
        )
    };
    app.press_with(at(10.0, 1.0), egui::Modifiers::CTRL | egui::Modifiers::ALT);
    assert_eq!(
        app.selection.current().map(|s| s.kind),
        Some(SelKind::Block)
    );
    app.move_to(at(3.0, 4.0));
    app.take_sent();
    app.release_at(at(3.0, 4.0));
    let p = |line, offset| Pos::new(ScreenView::Primary, line, offset);
    assert_eq!(
        app.take_sent(),
        [ClientMsg::SelectRange {
            term: term(1),
            range: PosRange::new(p(1, 10), p(4, 3)),
            block: true,
        }]
    );
    // The highlight is the rectangle: columns 3 to 10 on rows 1 to 4.
    let sel = app.selection.current().cloned().expect("a selection");
    let v = &app.mirror.term(term(1)).expect("a screen");
    let cells = crate::term_view::sel_range(&sel, &v.row_starts, v.grid.cols()).expect("visible");
    assert!(cells.block);
    assert_eq!(cells.cols_on_row(2, v.grid.cols()), Some((3, 11)));
}

#[test]
fn a_plain_drag_still_copies_a_stream() {
    use jetty_protocol::{Pos, PosRange, ScreenView};
    let mut app = stacked_with_panel();
    let inner = app.pane_rects(term(1)).0;
    let at = |col: f32, row: f32| {
        pos2(
            inner.left() + col * 8.0 + 4.0,
            inner.top() + row * 16.0 + 8.0,
        )
    };
    app.press_at(at(10.0, 1.0));
    app.move_to(at(3.0, 4.0));
    app.take_sent();
    app.release_at(at(3.0, 4.0));
    let p = |line, offset| Pos::new(ScreenView::Primary, line, offset);
    assert_eq!(
        app.take_sent(),
        [ClientMsg::SelectRange {
            term: term(1),
            range: PosRange::new(p(1, 10), p(4, 3)),
            block: false,
        }]
    );
}

/// A double click at `p` on terminal 1: two presses within the multi-click
/// window, in one frame.
fn double_click(app: &mut ClientApp, p: egui::Pos2) {
    use crate::test_events::primary;
    app.frame(FrameIn::new(vec![
        primary(p, true),
        primary(p, false),
        primary(p, true),
    ]));
}

#[test]
fn a_double_click_asks_for_the_word_with_the_configured_word_chars() {
    use jetty_protocol::{Pos, ScreenView, SpanKind};
    let mut app = stacked_with_panel();
    app.settings.get_mut().selection.word_chars = "_".to_owned();
    let inner = app.pane_rects(term(1)).0;
    double_click(&mut app, pos2(inner.left() + 4.0, inner.top() + 8.0));
    let spans: Vec<_> = app
        .take_sent()
        .into_iter()
        .filter_map(|m| match m {
            ClientMsg::Span {
                at,
                kind,
                word_chars,
                ..
            } => Some((at, kind, word_chars.to_string())),
            _ => None,
        })
        .collect();
    assert_eq!(
        spans,
        [(
            Pos::new(ScreenView::Primary, 0, 0),
            SpanKind::Word,
            "_".to_owned()
        )]
    );
}

#[test]
fn mouse_reports_carry_no_platform_bits() {
    // The key tap says Super and Num Lock are held; a mouse report keeps egui's three bits (ADR-0033). (Shift would
    // take the press for a selection.)
    let tap = crate::key_tags::FakeTap::default();
    let mut app = stacked_with_panel();
    app.set_key_tap(Box::new(tap.clone()));
    let mut v = term_view(80, 24, 0, 0);
    v.modes.mouse = MouseMode::Click;
    app.add_term(term(1), v);
    tap.set_mods(Some(
        jetty_platform::KeyMods::SUPER.union(jetty_platform::KeyMods::NUM_LOCK),
    ));
    app.frame(Vec::new());
    app.take_sent();
    let at = lane(&app, term(1)).center();
    app.frame(FrameIn::new(vec![egui::Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::ALT,
    }]));
    let mods: Vec<u8> = app
        .take_sent()
        .iter()
        .filter_map(|m| match m {
            ClientMsg::Mouse { term: t, event } if *t == term(1) => Some(event.mods),
            _ => None,
        })
        .collect();
    assert_eq!(mods, [2], "Alt alone");
}
