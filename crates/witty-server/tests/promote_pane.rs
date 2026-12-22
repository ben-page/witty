//! Promote Pane to Tab: a pane leaves its split for a new tab after its own,
//! still running, and only a window's own workspace's panes can be promoted.
//! On scripted terminals.

#![allow(clippy::expect_used)]
mod common;

use common::{TestServer, active_terms, attach, leaves, print_and_wait, type_reaches};
use witty_protocol::{ClientMsg, SplitDir, TerminalId};

#[test]
fn promote_pane_makes_a_tab_and_keeps_it_running() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, first) = attach(&server);
    c.send(&ClientMsg::Split {
        term: TerminalId::from(first),
        dir: SplitDir::Right,
    });
    let split = c.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    let b = leaves(&split.tabs[0])
        .into_iter()
        .find(|t| *t != first)
        .expect("the new pane");

    c.send(&ClientMsg::PromotePane {
        term: TerminalId::from(b),
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    assert_eq!(
        active_terms(&ws),
        vec![b],
        "the promoted pane's tab is active"
    );
    assert_eq!(leaves(&ws.tabs[0]), vec![first]);

    // Still running: input reaches its program, and its output is shown.
    type_reaches(&mut c, &spawner, b, "echo still\n");
    print_and_wait(&mut c, &spawner, b, "still-42");
    assert!(
        c.closed.as_ref().is_none_or(Vec::is_empty),
        "promoting is not closing: {:?}",
        c.closed
    );
}

#[test]
fn promote_pane_ignores_another_workspaces_terminal() {
    let (server, _spawner) = TestServer::scripted();
    let (mut one, first) = attach(&server);
    one.send(&ClientMsg::Split {
        term: TerminalId::from(first),
        dir: SplitDir::Right,
    });
    let split = one.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    let pane = leaves(&split.tabs[0])
        .into_iter()
        .find(|t| *t != first)
        .expect("the new pane");

    let (mut two, _) = attach(&server);
    assert_ne!(
        one.workspace.as_ref().map(|w| w.id),
        two.workspace.as_ref().map(|w| w.id)
    );
    two.send(&ClientMsg::PromotePane {
        term: TerminalId::from(pane),
    });
    // Once two's `Sync` is answered its PromotePane was handled, and a view
    // it changed was queued for one before one's own `Synced`.
    two.sync();
    one.sync();

    let view = one.workspace.as_ref().expect("view");
    assert_eq!(view.tabs.len(), 1, "no new tab");
    assert_eq!(leaves(&view.tabs[0]).len(), 2, "both panes stay split");
}

#[test]
fn swap_panes_requires_ownership_and_the_active_tab_and_keeps_both_sessions() {
    let (server, spawner) = TestServer::scripted();
    let (mut owner, first) = attach(&server);
    owner.send(&ClientMsg::Split {
        term: TerminalId::from(first),
        dir: SplitDir::Right,
    });
    let view = owner.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    let tab = view.tabs[0].id;
    let second = leaves(&view.tabs[0])[1];
    let focus = view.tabs[0].focused();
    let swap = |tab| ClientMsg::SwapPanes {
        tab,
        first: TerminalId::from(first),
        second: TerminalId::from(second),
    };
    let (mut other, _) = attach(&server);
    other.send(&swap(tab));
    other.sync();
    owner.send(&swap(witty_protocol::TabId(u64::MAX)));
    owner.send(&ClientMsg::NewTab { cwd_from: None });
    owner.wait_workspace(|w| w.tabs.len() == 2);
    owner.send(&swap(tab));
    owner.send(&ClientMsg::SelectTab { tab });
    let before = owner.wait_workspace(|w| w.active_tab == 0);
    assert_eq!(leaves(&before.tabs[0]), [first, second]);
    owner.send(&swap(tab));
    owner.sync();
    let after = owner.workspace.as_ref().expect("attached");
    assert_eq!(leaves(&after.tabs[0]), [second, first]);
    assert_eq!(after.tabs[0].focused(), focus);
    type_reaches(&mut owner, &spawner, first, "echo left\n");
    type_reaches(&mut owner, &spawner, second, "echo right\n");
}

#[test]
fn open_layout_starts_fresh_panes_and_honours_the_reviewed_workspace() {
    use witty_protocol::{LaunchCwd, LaunchSpec, LayoutLaunch, ServerMsg, WireName, WirePath};
    let (server, spawner) = TestServer::scripted();
    let (mut owner, first) = attach(&server);
    let original = owner.workspace.as_ref().unwrap().id;
    let pane = |name: &str, folder: &str, activity| {
        let spec = LaunchSpec {
            profile: WireName::cut(name),
            cwd: LaunchCwd::Path(WirePath::new(folder).unwrap()),
            ..LaunchSpec::default()
        };
        LayoutLaunch::Pane {
            layer: None,
            spec: Box::new(spec),
            activity,
        }
    };
    let open = ClientMsg::OpenLayout {
        workspace: original,
        name: WireName::cut("Agent split"),
        nodes: [
            LayoutLaunch::Split {
                dir: SplitDir::Right,
                ratio: 0.44,
            },
            pane("Tools", "/left", true),
            pane("Tests", "/right", false),
        ]
        .into(),
    };
    owner.send(&open);
    let ws = owner.wait_workspace(|ws| ws.id != original && ws.terminals.len() == 2);
    let terms = active_terms(&ws);
    assert!(!terms.contains(&first));
    assert_eq!(ws.terminals[0].cwd.as_deref(), Some("/left"));
    assert_eq!(ws.terminals[1].cwd.as_deref(), Some("/right"));
    assert_eq!(ws.terminals[0].profile.as_deref(), Some("Tools"));
    assert_eq!(ws.terminals[1].profile.as_deref(), Some("Tests"));
    owner.wait_for("activity choices",|_,msg|matches!(msg,ServerMsg::LayoutPanels{workspace,choices} if *workspace==ws.id && choices.as_slice()==[(TerminalId(terms[0]),true),(TerminalId(terms[1]),false)]));
    owner.send(&open);
    owner.sync();
    assert_eq!(owner.workspace.as_ref().unwrap().id, ws.id);
    type_reaches(&mut owner, &spawner, terms[0], "live");
}

#[test]
fn arrange_panes_requires_ownership_and_a_hidden_stack_member_is_not_broadcast_to() {
    use witty_protocol::{BroadcastChoice, BroadcastInput, PaneAction, PaneLayer, WireText};
    let (server, spawner) = TestServer::scripted();
    let (mut c, a) = attach(&server);
    for _ in 0..2 {
        c.send(&ClientMsg::Split {
            term: TerminalId(a),
            dir: SplitDir::Right,
        });
    }
    let view = c.wait_workspace(|ws| ws.terminals.len() == 3);
    let [a, b, d] = <[u64; 3]>::try_from(active_terms(&view)).unwrap();
    let tab = view.tabs[0].id;
    let arrange = |term, action| ClientMsg::ArrangePane {
        tab,
        term: TerminalId(term),
        action,
    };
    let (mut other, _) = attach(&server);
    other.send(&arrange(d, PaneAction::Float));
    other.sync();
    c.send(&arrange(a, PaneAction::StackWith(TerminalId(b))));
    let ws = c.wait_workspace(|w| w.tabs[0].layers.len() >= 2);
    assert_eq!(ws.tabs[0].layers.len(), 2);
    c.send(&ClientMsg::WindowFocused { focused: true });
    let group = |choice| ClientMsg::Broadcast {
        tab,
        focused: TerminalId(a),
        members: [
            (TerminalId(a), BroadcastChoice::Selected),
            (TerminalId(b), choice),
            (TerminalId(d), BroadcastChoice::Selected),
        ]
        .into(),
        input: BroadcastInput::Text(WireText::cut("one")),
    };
    c.send(&group(BroadcastChoice::Selected));
    c.send(&group(BroadcastChoice::Excluded));
    c.sync();
    assert_eq!(common::written(&spawner, a), "one");
    assert_eq!(common::written(&spawner, b), "");
    assert_eq!(common::written(&spawner, d), "one");
    c.send(&arrange(d, PaneAction::Float));
    c.send(&arrange(d, PaneAction::Pin));
    c.wait_workspace(|w| {
        w.tabs[0]
            .layers
            .iter()
            .any(|(_, l)| matches!(l, PaneLayer::Float { pinned: true, .. }))
    });
    c.send(&arrange(d, PaneAction::Dock));
    c.wait_workspace(|w| w.tabs[0].layers.len() == 2);
}
