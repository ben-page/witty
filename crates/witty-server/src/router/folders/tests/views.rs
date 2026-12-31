//! Folder changes in a workspace view and in the Overview.

use super::*;
use crate::router::test_support::router_with;
use witty_protocol::{TabId, WireName};

fn poll(h: &mut RouterHarness) {
    let mut now = h.r.now;
    now.at = h.next_poll;
    h.tick(now);
}

/// The folder and title of terminal `t` in each Overview sent.
fn overview_folders(sent: &[ServerMsg], t: TerminalId) -> Vec<(&str, &str)> {
    sent.iter()
        .filter_map(|m| {
            let ServerMsg::Overview(v) = m else {
                return None;
            };
            let term = v
                .workspaces
                .iter()
                .flat_map(|w| {
                    w.tabs
                        .iter()
                        .flat_map(|tab| tab.terminals.iter())
                        .chain(&w.scratch_terminal)
                })
                .find(|o| o.view.id == t.into())
                .expect("terminal in Overview");
            Some((
                term.view.cwd.as_ref().expect("folder").as_str(),
                term.view.title.as_str(),
            ))
        })
        .collect()
}

/// Neither a detached workspace nor a change in the unfocused pane needs a new tab title.
#[test]
fn a_hidden_terminals_new_folder_reaches_the_overview() {
    const TRAY: u64 = 2;
    for detached in [true, false] {
        let (mut h, t, calls) = started_in("/a");
        h.attach(TRAY, AttachTo::Tray { launch_token: None });
        let action = if detached {
            ClientMsg::Detach
        } else {
            ClientMsg::Split {
                term: t.into(),
                dir: SplitDir::Right,
            }
        };
        h.from(W, action, RouterHarness::at(0));
        // Let busy flags settle before moving, so those cannot trigger the Overview.
        for _ in 0..4 {
            poll(&mut h);
        }
        let _ = h.sent(TRAY);
        h.terminal(t).set_cwd(Some("/b".into()));
        for _ in 0..if detached { 4 } else { 1 } {
            poll(&mut h);
        }
        assert_eq!(calls.locates(t).last(), Some(&at("/b", "/b")));
        assert_eq!(
            overview_folders(&h.sent(TRAY), t),
            [("/b", "b")],
            "detached = {detached}"
        );
    }
}

/// Leave the first tab's title following its folder and rename the second.
fn two_tabs_in_a() -> (RouterHarness, TerminalId, TabId) {
    let (mut h, t, _) = started_in("/a");
    h.from(
        W,
        ClientMsg::NewTab { cwd_from: None },
        RouterHarness::at(0),
    );
    h.from(
        W,
        ClientMsg::SubscribeOverview { on: true },
        RouterHarness::at(0),
    );
    let tab = h
        .sent(W)
        .into_iter()
        .find_map(|m| match m {
            ServerMsg::Workspace(v) => Some(v.tabs[1].id),
            _ => None,
        })
        .expect("two tabs");
    (h, t, tab)
}

fn rename(h: &mut RouterHarness, tab: TabId, title: &str) {
    h.from(
        W,
        ClientMsg::RenameTab {
            tab,
            title: Some(WireName::cut(title)),
        },
        RouterHarness::at(0),
    );
}

#[test]
fn a_folder_left_before_the_poll_is_never_shown() {
    let (mut h, t, tab) = two_tabs_in_a();
    h.terminal(t).set_cwd(Some("/b".into()));
    rename(&mut h, tab, "other");
    let sent = h.sent(W);
    assert_eq!(overview_folders(&sent, t), [("/a", "a")]);
    assert!(sent.iter().any(|m| matches!(m, ServerMsg::Workspace(_))));
    h.terminal(t).set_cwd(Some("/a".into()));
    poll(&mut h);
    let after = h.sent(W);
    for folder in overview_folders(&after, t) {
        assert_eq!(folder, ("/a", "a"));
    }
    for m in sent.iter().chain(&after) {
        if let ServerMsg::Workspace(v) = m {
            assert_eq!(v.tabs[0].title, "a");
        }
    }
}

#[test]
fn a_view_reads_no_folder() {
    let (mut h, t, tab) = two_tabs_in_a();
    let shell = h.terminal(t);
    let reads = shell.cwd_reads();
    for i in 0..10 {
        rename(&mut h, tab, &i.to_string());
        assert_eq!(overview_folders(&h.sent(W), t), [("/a", "a")]);
    }
    assert_eq!(shell.cwd_reads(), reads);
}

#[test]
fn a_new_tabs_first_view_names_its_folder() {
    let scripts = ScriptedSpawner::new();
    let mut h = RouterHarness::new(config());
    // The harness normally replaces the configured spawner. Use the one that starts in /os.
    h.r = router_with(Arc::new(StartsInOs(Arc::clone(&scripts))));
    let now = h.r.now;
    h.next_poll = h.r.status.next_poll_after(now.at);
    h.attach(W, AttachTo::Default);
    h.from(W, ClientMsg::SubscribeOverview { on: true }, now);
    let _ = h.sent(W);
    let source = scripts.specs()[0].0;
    // Even a child asked to inherit /source starts in /os.
    scripts
        .terminal(source)
        .unwrap()
        .set_cwd(Some("/source".into()));
    for action in [
        ClientMsg::Split {
            term: source.into(),
            dir: SplitDir::Right,
        },
        ClientMsg::NewTab { cwd_from: None },
        ClientMsg::NewTab {
            cwd_from: Some(source.into()),
        },
        ClientMsg::ToggleScratch,
    ] {
        let scratch = matches!(action, ClientMsg::ToggleScratch);
        let before = scripts.specs().len();
        h.from(W, action, now);
        let t = scripts.specs()[before].0;
        let sent = h.sent(W);
        assert_eq!(overview_folders(&sent, t), [("/os", "os")]);
        let workspace = sent
            .iter()
            .find_map(|m| match m {
                ServerMsg::Workspace(v) => Some(v),
                _ => None,
            })
            .expect("first view");
        if scratch {
            assert_eq!(workspace.scratch.as_ref().expect("scratch").term, t.into());
        } else {
            let tab = workspace
                .tabs
                .iter()
                .find(|tab| tab.focused().expect("terminal tab") == t.into())
                .expect("new pane focused");
            assert_eq!(tab.focused(), Some(t.into()));
            let term = workspace.terminals.iter().find(|v| v.id == t.into());
            assert_eq!(term.expect("the new pane's view").title, "os");
            scripts.terminal(t).unwrap().set_cwd(Some("/source".into()));
        }
    }
}

#[test]
fn a_directory_change_reaches_the_tab_even_with_a_fixed_title() {
    let (mut h, t, _) = started_in("/a");
    let ws = h.r.connections.workspace_of(WindowId::from(W)).unwrap();
    let id = h.r.model.workspace(ws).unwrap().tabs[0].id;
    rename(&mut h, id.into(), "build");
    let _ = h.sent(W);
    h.terminal(t).set_cwd(Some("/new/folder".into()));
    poll(&mut h);
    let (tab, term) = h
        .sent(W)
        .into_iter()
        .find_map(|m| match m {
            ServerMsg::Workspace(v) => Some((v.tabs[0].clone(), v.terminals[0].clone())),
            _ => None,
        })
        .expect("updated workspace for the tooltip");
    assert_eq!(tab.title, "build");
    assert!(tab.custom_title);
    assert_eq!(term.cwd.as_deref(), Some("/new/folder"));
    assert_eq!(term.title, "folder");
}
