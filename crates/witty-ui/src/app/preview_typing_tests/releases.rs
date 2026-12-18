//! Finish input while the server still accepts it for the old preview.

use super::*;
use crate::app::overview_tests::{other_workspace, row_center, with_preview};
use crate::app::test_support::window;
use crate::test_events::release;
use witty_protocol::{AttachTo, ServerMsg};

fn preview(n: u64) -> ClientMsg {
    ClientMsg::Preview {
        term: Some(term(n)),
    }
}

/// A held key from another window's terminal, with both press and focus reported.
fn held_in_nine() -> ClientApp {
    hold_b(previewing_nine(false, false, true))
}

fn hold_b(mut app: ClientApp) -> ClientApp {
    app.frame(FrameIn::idle().after(0.1));
    move_keyboard(&mut app, KeyboardAt::Preview);
    app.frame(vec![press(Key::B), text("b")]);
    let sent = app.take_sent();
    assert!(sent.contains(&focus(9, true)), "{sent:?}");
    assert_eq!(sent.iter().find_map(key_text), Some((term(9), "b")));
    app
}

fn focus(t: u64, focused: bool) -> ClientMsg {
    ClientMsg::FocusReport {
        term: term(t),
        focused,
    }
}

/// All messages that change the preview's typing permission, focus or held keys.
fn transitions(app: &ClientApp) -> Vec<ClientMsg> {
    app.take_sent()
        .into_iter()
        .filter(|m| {
            matches!(
                m,
                ClientMsg::Key { .. }
                    | ClientMsg::FocusReport { .. }
                    | ClientMsg::Preview { .. }
                    | ClientMsg::SubscribeOverview { .. }
            )
        })
        .collect()
}

fn b_up() -> ClientMsg {
    ClientMsg::Key {
        term: term(9),
        event: crate::input::key_event(Key::B, Some(Key::B), Modifiers::NONE, KeyKind::Release, "")
            .expect("B"),
    }
}

#[test]
fn the_preview_releases_its_key_and_focus_before_naming_another_terminal() {
    let mut app = held_in_nine();
    select_term(&mut app, term(1));
    app.frame(FrameIn::idle().after(0.1));
    assert_eq!(
        transitions(&app),
        [b_up(), focus(9, false), preview(1), focus(1, true)]
    );
    app.frame(vec![release(Key::B, Modifiers::NONE)]);
    assert_eq!(transitions(&app), []);
}

#[test]
fn closing_the_overview_releases_the_preview_before_unsubscribing() {
    let mut app = held_in_nine();
    app.close_overview();
    assert_eq!(
        transitions(&app),
        [
            b_up(),
            focus(9, false),
            ClientMsg::SubscribeOverview { on: false },
            ClientMsg::Preview { term: None },
        ]
    );
    app.frame(vec![release(Key::B, Modifiers::NONE)]);
    assert_eq!(transitions(&app), [focus(1, true)]);
}

#[test]
fn returning_to_the_same_preview_in_one_frame_does_not_lose_its_release() {
    let mut app = held_in_nine();
    select_term(&mut app, term(1));
    select_term(&mut app, term(9));
    app.frame(vec![release(Key::B, Modifiers::NONE)]);
    assert_eq!(
        transitions(&app),
        [
            b_up(),
            focus(9, false),
            preview(1),
            preview(9),
            focus(9, true),
        ]
    );
}

fn click_one(app: &mut ClientApp) {
    let i = app
        .overview
        .as_ref()
        .expect("open")
        .rows()
        .iter()
        .position(|r| matches!(r, crate::overview::Row::Terminal { id, .. } if *id == term(1)))
        .expect("row");
    let p = row_center(app, i);
    let button = |pressed| crate::test_events::primary(p, pressed);
    app.frame(FrameIn::new(vec![egui::Event::PointerMoved(p), button(true)]).after(0.1));
    app.frame(FrameIn::new(vec![button(false)]).after(0.1));
}

#[test]
fn clicking_another_row_finishes_input_before_changing_the_preview() {
    let mut app = held_in_nine();
    click_one(&mut app);
    assert_eq!(app.previewed(), Some(term(1)));
    assert_eq!(transitions(&app), [b_up(), focus(9, false), preview(1)]);
}

#[test]
fn selecting_from_the_list_releases_only_the_sent_press_without_a_second_focus_out() {
    let mut app = held_in_nine();
    app.frame(vec![press(Key::B), text("b")]);
    assert!(
        matches!(&transitions(&app)[..], [ClientMsg::Key { event, .. }] if event.kind == KeyKind::Repeat)
    );
    move_keyboard(&mut app, KeyboardAt::List);
    assert_eq!(transitions(&app), [focus(9, false)]);
    select_term(&mut app, term(1));
    app.frame(FrameIn::idle());
    assert_eq!(transitions(&app), [b_up(), preview(1)]);
}

#[test]
fn switching_while_unfocused_never_repeats_focus_out() {
    let mut app = held_in_nine();
    app.frame(FrameIn::idle().focused(false));
    assert_eq!(transitions(&app), [focus(9, false)]);
    select_term(&mut app, term(1));
    app.frame(FrameIn::idle().focused(false));
    assert_eq!(transitions(&app), [b_up(), preview(1)]);
    app.frame(FrameIn::idle());
    assert_eq!(transitions(&app), [focus(1, true)]);
}

#[test]
fn reconnect_drops_the_old_previews_input() {
    let mut app = held_in_nine();
    let _peer = app.reconnect();
    app.show(split(SplitDir::Right, term(1), term(9)));
    app.mirror.focus(term(1));
    app.frame(vec![release(Key::B, Modifiers::NONE)]);
    assert_eq!(transitions(&app), [focus(1, true)]);
}

#[test]
fn the_upgrade_overlay_blocks_row_clicks() {
    let mut app = held_in_nine();
    app.deliver(ServerMsg::Upgrading);
    app.frame(FrameIn::idle());
    click_one(&mut app);
    assert_eq!(app.take_sent(), []);
    assert_eq!(app.previewed(), Some(term(9)));
}

#[test]
fn a_preview_change_during_upgrade_is_reported_after_abort() {
    let mut app = held_in_nine();
    // The reader delivered a view without row 9 just before the upgrade.
    app.deliver(ServerMsg::Overview(witty_view(&app)));
    app.deliver(ServerMsg::Upgrading);
    app.frame(FrameIn::idle());
    assert_eq!(app.take_sent(), []);
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("abort"),
    });
    app.frame(FrameIn::idle());
    let new = app.previewed().expect("another terminal");
    assert_ne!(new, term(9));
    assert_eq!(
        transitions(&app),
        [
            b_up(),
            focus(9, false),
            ClientMsg::Preview { term: Some(new) },
            ClientMsg::FocusReport {
                term: new,
                focused: true
            },
        ]
    );
}

#[test]
fn a_window_finishes_its_preview_before_leaving_the_server() {
    use crate::command::Command;
    use std::time::Duration;
    for action in [
        None,
        Some(Command::CloseWindow),
        Some(Command::OpenOverview),
    ] {
        let mut app = if matches!(action, Some(Command::OpenOverview)) {
            let mut app = ClientApp::for_test();
            app.expect_attach(&AttachTo::Overview);
            app.open_overview(OverviewRequest::Show);
            let mut view = witty_protocol::OverviewView::default();
            view.workspaces.try_push(other_workspace()).expect("room");
            app.overview_view(view);
            select_term(&mut app, term(9));
            hold_b(app)
        } else {
            held_in_nine()
        };
        if let Some(command) = action {
            app.run(command);
            app.send_focus_reports();
        }
        app.exit_within(Duration::ZERO, Duration::ZERO);
        let sent = app.take_sent();
        assert!(sent.starts_with(&[b_up(), focus(9, false)]), "{sent:?}");
        assert!(!sent.contains(&focus(9, true)), "{sent:?}");
    }
}

#[test]
fn a_preview_narrowed_during_upgrade_finishes_after_abort() {
    let mut app = held_in_nine();
    app.deliver(ServerMsg::Upgrading);
    let narrow = window(400., 800.);
    app.frame(FrameIn::idle().screen(narrow));
    assert_eq!(
        app.overview.as_ref().expect("open").keyboard(),
        KeyboardAt::Preview
    );
    assert_eq!(app.take_sent(), []);
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("stopped"),
    });
    app.frame(FrameIn::idle().screen(narrow));
    assert_eq!(
        transitions(&app),
        [b_up(), focus(9, false), ClientMsg::Preview { term: None }]
    );
}

#[test]
fn closing_on_the_same_terminal_keeps_its_focus() {
    let mut app = with_preview();
    move_keyboard(&mut app, KeyboardAt::Preview);
    assert!(app.take_sent().contains(&focus(1, true)));
    app.close_overview();
    app.frame(FrameIn::idle());
    assert_eq!(
        transitions(&app),
        [
            ClientMsg::SubscribeOverview { on: false },
            ClientMsg::Preview { term: None }
        ]
    );
}

#[test]
fn a_repeat_and_its_text_do_not_follow_the_selection() {
    let mut app = held_in_nine();
    select_term(&mut app, term(1));
    app.frame(vec![
        press(Key::B),
        text("b"),
        release(Key::B, Modifiers::NONE),
    ]);
    assert_eq!(
        transitions(&app),
        [b_up(), focus(9, false), preview(1), focus(1, true)]
    );
    app.frame(vec![press(Key::B), text("b")]);
    assert_eq!(
        app.take_sent().iter().find_map(key_text),
        Some((term(1), "b"))
    );
}

#[test]
fn a_release_under_the_upgrade_overlay_is_not_lost_on_abort() {
    let mut app = held_in_nine();
    app.deliver(ServerMsg::Upgrading);
    app.frame(vec![release(Key::B, Modifiers::NONE)]);
    assert_eq!(app.take_sent(), []);
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("stopped"),
    });
    app.frame(FrameIn::idle());
    assert_eq!(transitions(&app), [b_up()]);
}

#[test]
fn a_silent_upgrade_ends_the_old_press_on_the_live_connection() {
    let mut app = held_in_nine();
    app.deliver(ServerMsg::Upgrading);
    let since = app.upgrade.upgrading_since().expect("overlay");
    app.frame(vec![release(Key::B, Modifiers::NONE)]);
    assert_eq!(app.take_sent(), []);
    app.leave_silent_upgrade(since + crate::upgrade::UPGRADING_WAIT);
    app.frame(FrameIn::idle());
    assert_eq!(transitions(&app), [b_up()]);
}

#[test]
fn a_key_sent_to_no_terminal_owes_no_release() {
    let mut app = held_in_nine();
    let ov = app.overview.as_mut().expect("open");
    let i = ov
        .rows()
        .iter()
        .position(|r| matches!(r, crate::overview::Row::Workspace { .. }))
        .expect("workspace row");
    ov.select(i);
    app.frame(FrameIn::idle());
    assert_eq!(app.previewed(), None);
    app.take_sent();
    app.frame(vec![press(Key::C), text("c")]);
    select_term(&mut app, term(1));
    app.frame(vec![release(Key::C, Modifiers::NONE)]);
    let sent = app.take_sent();
    assert!(
        !sent.iter().any(|m| matches!(m, ClientMsg::Key { .. })),
        "{sent:?}"
    );
}
