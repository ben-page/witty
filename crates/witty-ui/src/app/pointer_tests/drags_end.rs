//! Pointer tests: drags that end with their tab, terminal, bar, dialog or Overview.

use egui::pos2;
use witty_config::SettingValue;
use witty_protocol::{
    ClientMsg, LayoutNode, OverviewRequest, SplitDir, TabId, TabView, TerminalId, WorkspaceView,
};

use super::{
    edge, grab, is_mouse_move, on_other_tab, stacked_with_panel, terminal_2_reports, thumb_of,
};
use crate::app::test_support::{FrameIn, split, term, term_view};
use crate::app::{ClientApp, Dialog};
use crate::overview::overlay::OverviewState;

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
    match app.mirror.workspace().expect("a workspace").tabs[i].nodes()[0] {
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
        tab.content = witty_protocol::TabContentView::Terminals {
            layout: witty_protocol::LayoutView {
                nodes: [LayoutNode::Leaf(term(2))].into(),
            },
            focused: term(2),
        };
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
        tab.content = witty_protocol::TabContentView::Terminals {
            layout: witty_protocol::LayoutView {
                nodes: [LayoutNode::Leaf(term(2))].into(),
            },
            focused: term(2),
        };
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
