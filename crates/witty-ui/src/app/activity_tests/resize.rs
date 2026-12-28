//! Resizes sent when an activity panel changes a pane's grid.

use witty_protocol::ClientMsg;

use super::{agent_beside_a_shell, ran_commands};
use crate::app::ClientApp;
use crate::app::overview_tests::{pane_size, resize, size_msgs};
use crate::app::test_support::{FrameIn, term};

/// Take every resize through the next frame. Later idle frames must send none.
fn resizes(app: &mut ClientApp) -> Vec<ClientMsg> {
    app.frame(FrameIn::idle());
    let sent = size_msgs(app.take_sent());
    for _ in 0..2 {
        app.frame(FrameIn::idle());
    }
    assert_eq!(size_msgs(app.take_sent()), vec![], "late resize");
    sent
}

#[test]
fn toggling_a_panel_resizes_only_its_terminal_once() {
    let mut app = agent_beside_a_shell(1);
    app.settle();
    for (target, other) in [(term(1), term(2)), (term(2), term(1))] {
        let full = pane_size(&app, target);
        let unchanged = pane_size(&app, other);
        app.toggle_activity_panel(target);
        let sent = resizes(&mut app);
        let narrow = pane_size(&app, target);
        assert!(narrow.0 < full.0);
        assert_eq!(narrow.1, full.1);
        assert_eq!(sent, [resize(target, narrow)]);
        assert_eq!(pane_size(&app, other), unchanged);

        app.toggle_activity_panel(target);
        assert_eq!(resizes(&mut app), [resize(target, full)]);
        assert_eq!(pane_size(&app, target), full);
        assert_eq!(pane_size(&app, other), unchanged);
    }
}

#[test]
fn activity_resizes_the_agent_once_only_when_its_panel_opens_or_closes() {
    for auto in [false, true] {
        let mut app = agent_beside_a_shell(0);
        app.settings.get_mut().activity_panel.open_for_agents = auto;
        app.settle();
        let full = pane_size(&app, term(1));
        let shell = pane_size(&app, term(2));
        assert!(!app.activity_panel_open(term(1)));

        ran_commands(&mut app, 1);
        let sent = resizes(&mut app);
        let current = pane_size(&app, term(1));
        assert_eq!(app.activity_panel_open(term(1)), auto);
        if auto {
            assert!(current.0 < full.0);
            assert_eq!(current.1, full.1);
            assert_eq!(sent, [resize(term(1), current)]);
        } else {
            assert_eq!(current, full);
            assert_eq!(sent, vec![]);
        }
        assert_eq!(pane_size(&app, term(2)), shell);

        ran_commands(&mut app, 2);
        assert_eq!(resizes(&mut app), vec![]);
        assert_eq!(pane_size(&app, term(1)), current);
        assert_eq!(pane_size(&app, term(2)), shell);

        ran_commands(&mut app, 0);
        let sent = resizes(&mut app);
        assert!(!app.activity_panel_open(term(1)));
        assert_eq!(pane_size(&app, term(1)), full);
        assert_eq!(pane_size(&app, term(2)), shell);
        if auto {
            assert_eq!(sent, [resize(term(1), full)]);
        } else {
            assert_eq!(sent, vec![]);
        }
    }
}

fn detect(app: &mut ClientApp, id: u64, adapter: &str) {
    app.mirror.insert_status(witty_protocol::TerminalView {
        id: term(id),
        agent: Some(witty_protocol::AgentView {
            adapter: witty_protocol::WireText::cut(adapter),
            ..Default::default()
        }),
        ..Default::default()
    });
    app.mirror.invalidate_layout();
}

#[test]
fn agent_panels_follow_the_adapter_across_changes_in_one_terminal() {
    let mut app = agent_beside_a_shell(1);
    app.settings.get_mut().activity_panel.open_for_agents = true;
    for (agent, open) in [
        ("claude-code", true),
        ("antigravity", true),
        ("codex", false),
    ] {
        detect(&mut app, 1, agent);
        assert_eq!(app.activity_panel_open(term(1)), open, "{agent}");
    }
    for (agent, key, choice) in [
        ("codex", "activity_panel.codex", "open"),
        ("claude-code", "activity_panel.claude_code", "closed"),
        ("antigravity", "activity_panel.antigravity", "closed"),
    ] {
        detect(&mut app, 1, agent);
        app.toggle_activity_panel(term(1));
        assert_eq!(
            app.take_saved(),
            [ClientApp::catalogue_edit(
                key,
                &witty_config::SettingValue::Str(choice.into())
            )]
        );
    }
    for (agent, open) in [
        ("claude-code", false),
        ("codex", true),
        ("antigravity", false),
        ("generic", true),
    ] {
        detect(&mut app, 1, agent);
        assert_eq!(app.activity_panel_open(term(1)), open, "{agent}");
    }
}

#[test]
fn agent_panels_in_a_split_do_not_resize_other_agents() {
    let mut app = agent_beside_a_shell(1);
    detect(&mut app, 1, "claude-code");
    detect(&mut app, 2, "codex");
    app.activity_message(
        term(2),
        &witty_protocol::ServerMsg::Activity {
            term: term(2),
            reset: true,
            entries: [witty_protocol::ActivityEntryView::default()].into(),
        },
    );
    app.settle();
    app.toggle_activity_panel(term(1));
    let sent = resizes(&mut app);
    assert_eq!(sent, [resize(term(1), pane_size(&app, term(1)))]);
    detect(&mut app, 2, "claude-code");
    let sent = resizes(&mut app);
    assert_eq!(sent, [resize(term(2), pane_size(&app, term(2)))]);
}

#[test]
fn agent_panels_keep_room_for_the_native_preview_on_open_and_drag() {
    let mut app = agent_beside_a_shell(1);
    detect(&mut app, 1, "codex");
    app.settings.get_mut().activity_panel.width_px = 450.;
    app.settle();
    app.toggle_activity_panel(term(1));
    assert_eq!(resizes(&mut app), []);
    assert!(app.activity_panel_item(term(1)).too_narrow);
    app.settings.get_mut().activity_panel.width_px = 300.;
    app.mirror.invalidate_layout();
    app.settle();
    assert!(!app.activity_panel_item(term(1)).too_narrow);
    let edge =
        crate::panes::panel_edge(app.panel_rect(term(1)), witty_config::PanelSide::Right).center();
    app.press_at(edge);
    let far = egui::pos2(200., edge.y);
    app.move_to(far);
    app.release_at(far);
    app.settle();
    assert_eq!(pane_size(&app, term(1)).0, 100);
    assert!(!app.activity_panel_item(term(1)).too_narrow);
}
