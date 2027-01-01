//! Pane layering uses the current tab's terminal identities.
use super::super::test_support::{FrameIn, term, text};
use super::*;
use witty_config::Action;
use witty_protocol::PaneLayer;

#[test]
fn a_stack_hides_the_inactive_member_and_exposes_a_focus_button() {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().unwrap().clone();
    ws.tabs[0].layers = [
        (
            term(1),
            PaneLayer::Stack {
                group: 0,
                active: true,
            },
        ),
        (
            term(2),
            PaneLayer::Stack {
                group: 0,
                active: false,
            },
        ),
    ]
    .into();
    app.show(ws);
    assert_eq!(app.mirror.tab_panes().len(), 1);
    assert!(app.mirror.pane(term(2)).is_none());
    app.frame(FrameIn::idle());
    let out = app.frame(FrameIn::idle());
    let at = text(&out, "Terminal 2").1.center();
    app.take_sent();
    app.move_to(at);
    for pressed in [true, false] {
        app.frame(FrameIn::new(vec![crate::test_events::primary(at, pressed)]).after(0.1));
    }
    assert!(
        app.take_sent()
            .contains(&ClientMsg::Focus { term: term(2) })
    );
}

#[test]
fn a_float_is_above_the_tiled_pane_and_its_pin_and_dock_controls_target_it() {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().unwrap().clone();
    ws.tabs[0].layers = [(
        term(1),
        PaneLayer::Float {
            pinned: false,
            order: 0,
        },
    )]
    .into();
    app.show(ws);
    let outer = app.mirror.pane(term(1)).unwrap().outer;
    assert!(outer.width() < app.mirror.area().width());
    assert_eq!(app.mirror.top_pane(outer.center()).unwrap().term, term(1));
    app.frame(FrameIn::idle());
    let out = app.frame(FrameIn::idle());
    text(&out, "Pin");
    text(&out, "Dock");
    app.take_sent();
    app.run_action(Action::PinPane);
    app.run_action(Action::DockPane);
    assert!(matches!(
        &app.take_sent()[..],
        [
            ClientMsg::ArrangePane {
                term: TerminalId(1),
                action: PaneAction::Pin,
                ..
            },
            ClientMsg::ArrangePane {
                term: TerminalId(1),
                action: PaneAction::Dock,
                ..
            }
        ]
    ));
}

#[test]
fn a_pane_whose_agent_asks_is_labelled_as_needing_you() {
    use witty_protocol::{AgentView, StatusView, TerminalView, WireName};
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().unwrap().clone();
    let mut agent = AgentView::default();
    agent.messages.asking = Some(WireName::cut("Price API"));
    ws.terminals = [TerminalView {
        id: term(1),
        status: StatusView::Working,
        agent: Some(agent),
        ..Default::default()
    }]
    .into();
    app.show(ws);
    assert_eq!(app.pane_label(term(1)), "Terminal 1 ● Needs you");
}
