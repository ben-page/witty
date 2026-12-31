//! UI tests for the Git tab's `Terminals` view: split list/inspector layout,
//! rich session metadata (status pills, status messages, agent icons and IDs,
//! profiles, directories, held commands, recent activity), sub-tab and query
//! filtering, empty states, compact navigation, and perceptual chrome surfaces.

use super::*;
use crate::app::test_support::{shapes, tabs};
use witty_protocol::{
    ActivityEntryView, AgentView, BranchView, ContextView, EntryStateView, StatusView,
    TerminalView, WireName, WireVec,
};

const SAMPLE_ICON: [[u8; 4]; 8] = [
    [20, 220, 128, 30],
    [128, 30, 236, 220],
    [60, 150, 196, 150],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
];

fn path(p: &str) -> WirePath {
    WirePath::new(p).expect("fits")
}

fn open_git_with_terminals(
    tab_specs: &[(u64, u64)],
    terminals: Vec<TerminalView>,
    source: Option<TerminalId>,
) -> ClientApp {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = tabs(tab_specs, 0);
    for t in terminals {
        ws.terminals.try_push(t).expect("room");
    }
    let mut git = tab(9);
    git.title = WireName::cut("Git · repo");
    if let TabContentView::Git { source: s, .. } = &mut git.content {
        *s = source;
    }
    ws.tabs.try_push(git).expect("room");
    ws.active_tab = u32::try_from(ws.tabs.len() - 1).expect("fits");
    app.show(ws);
    let s = GitSnapshot {
        root: path("/home/dev/repo"),
        repo: path("/home/dev/repo/.git"),
        branch: WireText::cut("main"),
        ..GitSnapshot::default()
    };
    app.git.views.get_mut(&TabId(9)).expect("view").receive(
        1,
        &GitQuery::Refresh,
        GitAnswer::Snapshot(Box::new(s)),
    );
    app.git.serial = 1;
    app.profiles.home = Some("/home/dev".into());
    app.frame(FrameIn::idle().after(0.05));
    app.take_sent();
    app
}

fn rich_agent_terminal(id: u64) -> TerminalView {
    TerminalView {
        title: WireName::default(),
        progress: None,
        place: None,
        id: term(id),
        context: Some(ContextView {
            repo: path("/home/dev/repo/.git"),
            repo_name: WireName::cut("witty"),
            worktree: Some(path("/home/dev/repo")),
            branch: BranchView::Named(WireName::cut("feat/terminals")),
        }),
        status: StatusView::NeedsYou,
        status_msg: Some(WireText::cut("Approve running cargo test")),
        agent: Some(AgentView {
            adapter: WireText::cut("claude"),
            name: WireName::cut("Claude Code"),
            title: Some(WireName::cut("Polish Terminals UX")),
            session_id: Some(WireText::cut("sess-9a8b7c")),
            icon: Some(SAMPLE_ICON),
            messages: witty_protocol::MessagesView::default(),
        }),
        profile: Some(WireName::cut("Agent")),
        cwd: None,
        held_command: Some(WireText::cut("claude --resume=sess-9a8b7c")),
    }
}

fn plain_shell_terminal(id: u64, status: StatusView) -> TerminalView {
    TerminalView {
        title: WireName::default(),
        progress: None,
        place: None,
        id: term(id),
        context: Some(ContextView {
            repo: path("/home/dev/repo/.git"),
            repo_name: WireName::cut("witty"),
            worktree: Some(path("/home/dev/repo")),
            branch: BranchView::Detached(WireName::cut("deadbeef")),
        }),
        status,
        status_msg: None,
        agent: None,
        profile: Some(WireName::cut("Zsh")),
        cwd: None,
        held_command: None,
    }
}

#[test]
fn inspector_displays_all_session_details_callouts_and_recent_commands() {
    let mut app = open_git_with_terminals(
        &[(3, 1), (4, 2)],
        vec![
            rich_agent_terminal(1),
            plain_shell_terminal(2, StatusView::Idle),
        ],
        Some(term(1)),
    );
    let mut ws = app.mirror.workspace().cloned().expect("ws");
    ws.tabs[0].title = WireName::cut("Claude session");
    ws.terminals[0].cwd = Some(path("/home/dev/repo/crates/witty-ui"));
    ws.tabs[1].title = WireName::cut("Build shell");
    ws.terminals[1].cwd = Some(path("/home/dev/repo"));
    app.show(ws);

    app.handle(ServerMsg::Activity {
        term: term(1),
        reset: true,
        entries: WireVec::cut(vec![
            ActivityEntryView {
                id: 1,
                command: WireText::cut("cargo check -p witty-ui"),
                state: EntryStateView::Passed,
                started_unix_ms: Some(1_000),
                duration_ms: Some(1_400),
                output_bytes: 120,
                output_truncated: false,
            },
            ActivityEntryView {
                id: 2,
                command: WireText::cut("cargo test -p witty-ui"),
                state: EntryStateView::Failed { exit: Some(101) },
                started_unix_ms: Some(3_000),
                duration_ms: Some(800),
                output_bytes: 512,
                output_truncated: false,
            },
        ]),
    });

    click(&mut app, "Terminals");
    let out = app.frame(FrameIn::idle().screen(window(1280.0, 960.0)));

    // Source terminal is auto-selected and its full session details are visible.
    text(&out, "Claude session");
    text(&out, "Needs you");
    text(&out, "Approve running cargo test");
    text(&out, "Held Command (Waiting for Re-run Confirmation)");
    text(&out, "claude --resume=sess-9a8b7c");
    text(&out, "Source terminal");
    text(&out, "Session Details");
    text(&out, "Claude Code");
    text(&out, "(claude)");
    text(&out, "Polish Terminals UX");
    text(&out, "sess-9a8b7c");
    text(&out, "Agent");
    text(&out, "~/repo/crates/witty-ui");
    text(&out, "feat/terminals");
    text(&out, "witty");
    text(&out, "Recent Commands");
    text(&out, "cargo check -p witty-ui");
    text(&out, "cargo test -p witty-ui");
    text(&out, "Exit 101");

    // Adapter icon vector strokes are painted in the UI (not flat monotone text).
    let line_segments = shapes(&out)
        .into_iter()
        .filter(|s| matches!(s, egui::Shape::LineSegment { .. }))
        .count();
    assert!(
        line_segments >= 6,
        "expected adapter icon strokes, got {line_segments}"
    );

    // Clicking Focus Terminal focuses the selected terminal.
    click(&mut app, "Focus Terminal");
    assert!(
        app.take_sent()
            .contains(&ClientMsg::Focus { term: term(1) })
    );
}

fn panel_text_positions(out: &egui::FullOutput, label: &str) -> Vec<egui::Pos2> {
    // Exclude the window's top menu/tab bar (above the Terminals filter header).
    let below = text(out, "Filter terminals…").1.bottom();
    shapes(out)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(t) if t.pos.y > below && t.galley.text() == label => {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn subtab_pills_and_query_filter_sessions_and_reset_restores_them() {
    let mut app = open_git_with_terminals(
        &[(3, 1), (4, 2)],
        vec![
            rich_agent_terminal(1),
            plain_shell_terminal(2, StatusView::Idle),
        ],
        Some(term(1)),
    );
    let mut ws = app.mirror.workspace().cloned().expect("ws");
    ws.tabs[0].title = WireName::cut("Agent tab");
    ws.tabs[1].title = WireName::cut("Plain shell");
    app.show(ws);

    click(&mut app, "Terminals");
    let out = app.frame(FrameIn::idle().screen(window(1280.0, 960.0)));
    assert_eq!(panel_text_positions(&out, "Agent tab").len(), 1);
    assert_eq!(panel_text_positions(&out, "Plain shell").len(), 1);

    // Switching to Agents filters out the plain shell.
    click(&mut app, "Agents");
    let out = app.frame(FrameIn::idle());
    assert_eq!(panel_text_positions(&out, "Agent tab").len(), 1);
    assert!(
        panel_text_positions(&out, "Plain shell").is_empty(),
        "Plain shell should be filtered out under Agents"
    );

    // Search query that matches nothing shows the filtered-empty state with Reset filters.
    app.git
        .views
        .get_mut(&TabId(9))
        .expect("view")
        .terminals
        .query = "nonexistent-session".into();
    let out = app.frame(FrameIn::idle());
    text(&out, "No terminals match the current filter.");
    click(&mut app, "Reset filters");
    let out = app.frame(FrameIn::idle());
    assert_eq!(panel_text_positions(&out, "Agent tab").len(), 1);
    assert_eq!(panel_text_positions(&out, "Plain shell").len(), 1);
}

/// The status filter and the count of those that need attention have the terminal of an agent that asks the user.
#[test]
fn an_agent_that_asks_needs_attention() {
    let mut asking = rich_agent_terminal(1);
    asking.status = StatusView::Working;
    asking.status_msg = None;
    asking.held_command = None;
    if let Some(a) = &mut asking.agent {
        a.messages.asking = Some(WireName::cut("Price API"));
    }
    let mut app = open_git_with_terminals(
        &[(3, 1), (4, 2)],
        vec![asking, plain_shell_terminal(2, StatusView::Working)],
        Some(term(1)),
    );
    let mut ws = app.mirror.workspace().cloned().expect("ws");
    ws.tabs[0].title = WireName::cut("Agent tab");
    ws.tabs[1].title = WireName::cut("Plain shell");
    app.show(ws);
    click(&mut app, "Terminals");
    let out = app.frame(FrameIn::idle().screen(window(1280.0, 960.0)));
    let says = |out: &egui::FullOutput, part: &str| {
        crate::app::test_support::shapes(out)
            .iter()
            .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text().contains(part)))
    };
    assert!(says(&out, "1 need attention"));
    for (filter, agent, shell) in [(StatusView::NeedsYou, 1, 0), (StatusView::Working, 0, 1)] {
        app.git
            .views
            .get_mut(&TabId(9))
            .expect("view")
            .terminals
            .status_filter = Some(filter);
        let out = app.frame(FrameIn::idle().screen(window(1280.0, 960.0)));
        let shown = ["Agent tab", "Plain shell"].map(|t| panel_text_positions(&out, t).len());
        assert_eq!(shown, [agent, shell], "{filter:?}");
    }
}

#[test]
fn empty_worktree_shows_framed_card_with_new_terminal_cta() {
    let mut app = open_git_with_terminals(&[(3, 1)], Vec::new(), None);
    click(&mut app, "Terminals");
    let out = app.frame(FrameIn::idle().screen(window(1280.0, 960.0)));
    text(&out, "No terminals in this repository");
    click(&mut app, "New Terminal Here");
    let sent = app.take_sent();
    assert!(
        sent.iter().any(|m| matches!(
            m,
            ClientMsg::Launch {
                spec,
                place: LaunchPlace::NewTab
            } if spec.cwd == LaunchCwd::Path(path("/home/dev/repo"))
        )),
        "expected New Terminal Here to launch in worktree root, got {sent:?}"
    );
}

#[test]
fn compact_layout_switches_between_list_and_inspector() {
    let mut app = open_git_with_terminals(&[(3, 1)], vec![rich_agent_terminal(1)], Some(term(1)));
    let mut ws = app.mirror.workspace().cloned().expect("ws");
    ws.tabs[0].title = WireName::cut("Compact agent");
    app.show(ws);

    click(&mut app, "Terminals");
    let compact = window(520.0, 680.0);
    // Let egui settle panel geometry after resizing into compact mode.
    let _ = app.frame(FrameIn::idle().screen(compact));
    let out = app.frame(FrameIn::idle().screen(compact));
    let positions = panel_text_positions(&out, "Compact agent");
    assert_eq!(
        positions.len(),
        1,
        "expected Compact agent row in compact list"
    );
    let pos = positions[0];
    app.frame(
        FrameIn::new(vec![egui::Event::PointerMoved(pos)])
            .screen(compact)
            .after(0.03),
    );
    for pressed in [true, false] {
        let e = crate::test_events::button(
            pos,
            egui::PointerButton::Primary,
            pressed,
            egui::Modifiers::NONE,
        );
        app.frame(FrameIn::new(vec![e]).screen(compact).after(0.03));
    }
    let detail_out = app.frame(FrameIn::idle().screen(compact).after(0.03));
    text(&detail_out, "← Back to list");
    text(&detail_out, "Session Details");

    let back = text(&detail_out, "← Back to list").1.center();
    app.frame(
        FrameIn::new(vec![egui::Event::PointerMoved(back)])
            .screen(compact)
            .after(0.03),
    );
    for pressed in [true, false] {
        let e = crate::test_events::button(
            back,
            egui::PointerButton::Primary,
            pressed,
            egui::Modifiers::NONE,
        );
        app.frame(FrameIn::new(vec![e]).screen(compact).after(0.03));
    }
    let list_out = app.frame(FrameIn::idle().screen(compact).after(0.03));
    text(&list_out, "Filter terminals…");
}

#[test]
fn terminals_uses_distinct_chrome_surfaces_on_dark_and_light_schemes() {
    for name in ["crisp-dark", "crisp-light"] {
        let mut app =
            open_git_with_terminals(&[(3, 1)], vec![rich_agent_terminal(1)], Some(term(1)));
        app.chrome = crate::chrome::chrome_colors(&witty_config::scheme(name).unwrap());
        click(&mut app, "Terminals");
        let out = app.frame(FrameIn::idle());
        let c = &app.chrome;

        // Top header bar sits on `well`, filter header on `card_header`,
        // detail body card on `card`, and inspector background on `field`.
        for (label, fill) in [
            ("All", c.well),
            ("Session Details", c.card_header),
            ("Approve running cargo test", c.card),
        ] {
            let at = text(&out, label).1.center();
            assert!(
                shapes(&out).into_iter().any(
                    |s| matches!(s, egui::Shape::Rect(r) if r.fill == fill && r.rect.contains(at))
                ),
                "{name}: expected {label:?} on surface {fill:?}"
            );
        }
    }
}
