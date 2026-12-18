//! A terminal away from a window and back before its next frame (#702).

use witty_protocol::{ServerMsg, SplitDir, WireText};
use witty_render::GridLimit;

use super::ClientApp;
use super::overview_tests::{pane_size, resize, size_msgs, with_preview};
use super::test_support::{FrameIn, split, tabs, term, with_scratch};
use crate::mirror::test_views::update;

#[test]
fn each_return_sizes_just_the_returning_pane_once_without_chasing_stale_updates() {
    let mut app = ClientApp::for_test();
    let mut ws = split(SplitDir::Right, term(1), term(2));
    app.show(ws.clone());
    app.frame(FrameIn::idle());
    let expected = resize(term(1), pane_size(&app, term(1)));
    assert!(size_msgs(app.take_sent()).contains(&expected));
    assert_ne!(pane_size(&app, term(1)), (4, 2));

    // A 4 by 2 screen can predate the last resize. It is no reason to send again.
    app.deliver(ServerMsg::Workspace(ws.clone()));
    app.deliver(ServerMsg::TermUpdate(update(1, 1)));
    app.frame(FrameIn::idle());
    assert_eq!(size_msgs(app.take_sent()), vec![]);

    ws.resize_after_return = [term(1)].into();
    for trip in 0..2 {
        // Two returns before one frame need just one correction. It can itself be lost on the next trip.
        app.deliver(ServerMsg::Workspace(ws.clone()));
        app.deliver(ServerMsg::Workspace(ws.clone()));
        assert_eq!(size_msgs(app.take_sent()), vec![]);
        for n in 0..3 {
            app.deliver(ServerMsg::TermUpdate(update(1, 2 + 3 * trip + n)));
            app.frame(FrameIn::idle().after(0.1));
        }
        assert_eq!(size_msgs(app.take_sent()), std::slice::from_ref(&expected));
    }
}

#[test]
fn both_views_in_one_drain_still_forget_the_departed_panes_size() {
    let mut app = ClientApp::for_test();
    let ws = split(SplitDir::Right, term(1), term(2));
    app.show(ws.clone());
    app.frame(FrameIn::idle());
    let initial = size_msgs(app.take_sent());
    let peer = app.peer();
    peer.deliver(ServerMsg::Workspace(split(
        SplitDir::Right,
        term(3),
        term(2),
    )));
    peer.deliver(ServerMsg::Workspace(ws.clone()));
    app.drain();
    app.frame(FrameIn::idle());
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(1), pane_size(&app, term(1)))]
    );

    app.reconnect();
    app.deliver(ServerMsg::Workspace(ws));
    app.frame(FrameIn::idle());
    assert_eq!(size_msgs(app.take_sent()), initial);
}

#[test]
fn a_hidden_tab_and_scratch_wait_until_shown_and_use_the_renderer_limit() {
    let mut app = ClientApp::for_test();
    app.grid_limit = GridLimit::from_buffer_size(1);
    let shown = with_scratch(tabs(&[(1, 1), (2, 2)], 0), term(3));
    app.show(shown.clone());
    app.frame(FrameIn::idle());
    let initial = size_msgs(app.take_sent());
    for id in [term(1), term(3)] {
        assert!(initial.contains(&resize(id, (pane_size(&app, id).0, 1))));
    }

    let mut hidden = shown.clone();
    hidden.active_tab = 1;
    hidden.scratch.as_mut().unwrap().shown = false;
    app.deliver(ServerMsg::Workspace(hidden.clone()));
    app.frame(FrameIn::idle());
    app.take_sent();
    hidden.resize_after_return = [term(1), term(3)].into();
    app.deliver(ServerMsg::Workspace(hidden));
    app.frame(FrameIn::idle());
    assert_eq!(size_msgs(app.take_sent()), vec![]);
    app.deliver(ServerMsg::Workspace(shown));
    app.frame(FrameIn::idle());
    assert_eq!(size_msgs(app.take_sent()), initial);
}

#[test]
fn the_preview_does_not_size_a_returning_pane_in_a_hidden_tab() {
    let mut app = with_preview();
    let mut hidden = tabs(&[(1, 1), (2, 2)], 1);
    hidden.resize_after_return = [term(1)].into();
    app.deliver(ServerMsg::Workspace(hidden));
    app.frame(FrameIn::idle());
    assert_eq!(app.previewed(), Some(term(1)));
    assert_eq!(app.mirror.last_resize(term(1)), None);
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(2), pane_size(&app, term(2)))]
    );
}

#[test]
fn a_return_during_an_upgrade_waits_for_the_abort() {
    let mut app = ClientApp::for_test();
    let mut ws = tabs(&[(1, 1)], 0);
    app.show(ws.clone());
    app.frame(FrameIn::idle());
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(1), pane_size(&app, term(1)))]
    );
    ws.resize_after_return = [term(1)].into();
    app.deliver(ServerMsg::Upgrading);
    app.deliver(ServerMsg::Workspace(ws));
    app.frame(FrameIn::idle());
    assert_eq!(size_msgs(app.take_sent()), vec![]);
    assert_eq!(app.mirror.last_resize(term(1)), None);
    // The warning on abort changes the available height. Ask for the current size.
    app.deliver(ServerMsg::UpgradeAborted {
        text: WireText::cut("The upgrade did not finish."),
    });
    app.frame(FrameIn::idle());
    assert_eq!(
        size_msgs(app.take_sent()),
        [resize(term(1), pane_size(&app, term(1)))]
    );
}
