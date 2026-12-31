//! The current-tab checklist, cancellation and paste policy through a headless window.
use super::*;
use crate::app::test_support::{FrameIn, text};
use crate::paste_check::PasteKind;
use witty_config::Action;
use witty_protocol::{StatusView, TerminalView};

fn split_window() -> ClientApp {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().unwrap().clone();
    for n in [1, 2] {
        let mut info = TerminalView::default();
        info.id = TerminalId(n);
        ws.terminals.try_push(info).unwrap();
    }
    app.show(ws);
    app
}

fn active() -> ClientApp {
    let mut app = split_window();
    let mut review = app.review().unwrap();
    assert_eq!(review.selected(), 0);
    for (_, choice) in &mut review.members {
        *choice = BroadcastChoice::Selected;
    }
    app.begin_broadcast(review);
    assert!(app.broadcast.is_some());
    app.take_sent();
    app
}

#[test]
fn explicit_review_then_visible_stop_restores_ordinary_input() {
    let mut app = split_window();
    app.run_action(Action::BroadcastInput);
    for label in [
        "Pane 1 · Terminal 1",
        "Pane 2 · Terminal 2",
        "Start broadcast",
    ] {
        app.frame(FrameIn::idle());
        let out = app.frame(FrameIn::idle());
        let at = text(&out, label).1.center();
        app.click_dialog(at);
    }
    assert!(app.broadcast.is_some());
    app.take_sent();
    app.send_text("yes".into());
    assert!(
        matches!(&app.take_sent()[..],[ClientMsg::Broadcast {input:BroadcastInput::Text(_),members,..}] if members.len()==2)
    );
    app.frame(FrameIn::idle());
    let out = app.frame(FrameIn::idle());
    let at = text(&out, "Stop broadcast").1.center();
    app.move_to(at);
    for pressed in [true, false] {
        app.frame(FrameIn::new(vec![crate::test_events::primary(at, pressed)]).after(0.1));
    }
    assert!(app.broadcast.is_none());
    app.take_sent();
    app.send_text("single".into());
    assert!(matches!(
        &app.take_sent()[..],
        [ClientMsg::Text {
            term: TerminalId(1),
            ..
        }]
    ));
}

#[test]
fn review_excludes_prompts_and_held_commands_and_rejects_zoom() {
    let mut app = split_window();
    let mut ws = app.mirror.workspace().unwrap().clone();
    ws.terminals[0].status = StatusView::NeedsYou;
    ws.terminals[1].held_command = Some(witty_protocol::WireText::cut("held".to_owned()));
    app.show(ws);
    let review = app.review().unwrap();
    assert!(
        review
            .members
            .iter()
            .all(|(_, c)| *c == BroadcastChoice::Excluded)
    );
    app.begin_broadcast(review);
    assert!(app.broadcast.is_none());
    app.zoom_pane(TerminalId(1));
    assert!(app.review().is_none());
}

/// The server gives no broadcast to a terminal whose agent asks the user about its messages, as to one that needs them.
#[test]
fn review_excludes_an_agent_that_asks() {
    let asking = |app: &ClientApp| {
        let mut ws = app.mirror.workspace().unwrap().clone();
        let mut agent = witty_protocol::AgentView::default();
        agent.messages.asking = Some(witty_protocol::WireName::cut("Price API"));
        ws.terminals[1].agent = Some(agent);
        ws
    };
    let mut app = split_window();
    let ws = asking(&app);
    app.show(ws);
    let review = app.review().unwrap();
    let choices: Vec<_> = review.members.iter().map(|&(_, c)| c).collect();
    assert_eq!(
        choices,
        [BroadcastChoice::Unchecked, BroadcastChoice::Excluded]
    );
    assert_eq!(review.labels[1], "Pane 2 · Terminal 2 · Needs you");
    // One that starts to ask ends it.
    let mut app = active();
    let ws = asking(&app);
    app.show(ws);
    assert!(app.broadcast.is_none());
}

#[test]
fn membership_prompt_focus_and_overview_changes_cancel() {
    let mut app = active();
    app.lose_window_focus();
    assert!(app.broadcast.is_none());
    let mut app = active();
    app.focus(TerminalId(2));
    assert!(app.broadcast.is_none());
    let mut app = active();
    app.toggle_overview();
    assert!(app.broadcast.is_none());
    let mut app = active();
    let mut ws = app.mirror.workspace().unwrap().clone();
    ws.terminals[1].status = StatusView::NeedsYou;
    app.show(ws);
    assert!(app.broadcast.is_none());
    let mut app = active();
    app.show(crate::app::test_support::tabs(&[(0, 1)], 0));
    assert!(app.broadcast.is_none());
}

#[test]
fn broadcast_paste_uses_the_strictest_mode_and_cannot_leak_after_stop() {
    let mut app = active();
    app.mirror
        .term_mut(TerminalId(1))
        .unwrap()
        .modes
        .bracketed_paste = true;
    app.paste_to(TerminalId(1), "a\nb", PasteKind::Plain);
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::Paste { .. })));
    app.stop_broadcast();
    assert!(!app.dialog.is_open());
    assert_eq!(app.take_sent(), []);
}

#[test]
fn a_clipboard_question_stops_the_group_before_any_answer() {
    let mut app = active();
    app.frame(FrameIn::idle());
    assert!(app.broadcast.is_some());
    app.ask_clipboard(TerminalId(1), 64, 3);
    assert!(matches!(app.dialog.as_ref(), Some(Dialog::Clipboard(_))));
    assert!(app.broadcast.is_none());
}
