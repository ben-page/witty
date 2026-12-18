//! Routing through the actual tab strip, upgrade overlay and scratch input.
use super::*;

#[test]
fn an_aborted_upgrade_restarts_only_an_approved_read() {
    for in_flight in [false, true] {
        let mut app = ClientApp::keyboard_on_1();
        let mut ws = app.mirror.workspace().cloned().expect("workspace");
        ws.tabs.try_push(tab(9)).expect("room");
        ws.active_tab = 1;
        app.show(ws);
        let view = app.git.views.get_mut(&TabId(9)).expect("view");
        view.receive(1, GitQuery::Refresh, files(&["src"]));
        app.git.serial = 2;
        if in_flight {
            view.start(2, &GitQuery::Refresh, 1.0);
        }
        app.take_sent();
        app.handle(ServerMsg::Upgrading);
        app.frame(FrameIn::idle().after(0.1));
        assert_eq!(app.take_sent(), Vec::new());
        assert!(app.git.views[&TabId(9)].pending.is_none());
        app.handle(ServerMsg::UpgradeAborted {
            text: WireText::cut("The upgrade did not finish."),
        });
        app.frame(FrameIn::idle().after(0.1));
        assert_eq!(read_sent(&app).1, GitQuery::Refresh);
    }
}

#[test]
fn a_branch_click_uses_the_terminal_it_was_drawn_for() {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = app.mirror.workspace().cloned().expect("workspace");
    ws.terminals
        .try_push(witty_protocol::TerminalView {
            id: term(1),
            context: Some(ContextView {
                worktree: WirePath::new("/repo"),
                branch: witty_protocol::BranchView::Named(witty_protocol::WireName::cut(
                    "branch-one",
                )),
                ..ContextView::default()
            }),
            ..witty_protocol::TerminalView::default()
        })
        .expect("room");
    ws.tabs.try_push(tab(9)).expect("room");
    ws.active_tab = 1;
    let workspace = ws.id;
    app.show(ws);
    app.frame(FrameIn::idle());
    app.take_sent();
    click(&mut app, "branch-one");
    let sent = app.take_sent();
    assert!(
        sent.contains(&ClientMsg::OpenGit {
            workspace,
            target: GitOpen::Terminal(term(1)),
            another: false
        }),
        "{sent:?}"
    );
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ClientMsg::SelectTab { .. } | ClientMsg::GitRead { .. }))
    );
}
