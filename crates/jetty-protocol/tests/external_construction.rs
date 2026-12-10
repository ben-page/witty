//! Proves another crate builds every wire struct with a struct literal that names each field, so a new field is a
//! compile error at every builder.
#![allow(clippy::unwrap_used)]

use jetty_protocol::{
    ActivityEntryView, AgentView, AttachTo, AttentionView, BranchView, CaseMode, ClientEnv,
    ClientMsg, ClientPrefs, Color, ConsentView, ContextView, CursorShape, CursorView,
    DesktopServicesView, Direction, EncodedRow, EntryStateView, KeyCode, KeyEvent, KeyKind,
    KeyName, LaunchCwd, LaunchPlace, LaunchSpec, LayoutNode, LayoutView, LinkTargetView, LinkView,
    Modes, MouseEvent, MouseKind, MouseMode, NotificationView, NotifySourceView, OccasionView,
    OverviewTab, OverviewTerminal, OverviewView, OverviewWorkspace, PatternKind, Pos, PosRange,
    Run, ScratchView, ScreenView, SearchQuery, ServerMsg, SessionId, SessionView, StatusView,
    Style, TabId, TabView, TermUpdate, TerminalId, TerminalView, UrgencyView, WindowId,
    WindowModeView, WorkspaceId, WorkspaceSummary, WorkspaceView, flags,
};

/// Encodes `msg`, decodes it again and checks it survives unchanged.
fn round_trip<T>(msg: &T)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let mut wire = Vec::new();
    jetty_protocol::write_msg(&mut wire, msg).unwrap();
    let back: T = jetty_protocol::FrameReader::new(wire.as_slice())
        .read_msg()
        .unwrap()
        .unwrap();
    assert_eq!(&back, msg);
}

fn pos(line: u64, offset: u32) -> Pos {
    Pos {
        screen: ScreenView::Alternate,
        line,
        offset,
    }
}

fn terminal_view(id: u64) -> TerminalView {
    TerminalView {
        id: TerminalId(id),
        context: Some(ContextView {
            repo: jetty_protocol::WirePath::new("/r/.git").unwrap(),
            repo_name: "r".into(),
            worktree: Some(jetty_protocol::WirePath::new("/r/wt").unwrap()),
            branch: BranchView::Detached("abc1234".into()),
        }),
        status: StatusView::NeedsYou,
        status_msg: Some("waiting".into()),
        agent: Some(AgentView {
            adapter: "claude-code".into(),
            name: "Claude Code".into(),
            title: Some("fixing".into()),
            session_id: Some("s1".into()),
        }),
        profile: Some("Claude Code here".into()),
        held_command: Some("make".into()),
    }
}

fn overview_terminal(id: u64) -> OverviewTerminal {
    OverviewTerminal {
        view: terminal_view(id),
        title: "zsh".into(),
        cwd: Some(jetty_protocol::WirePath::new("/home").unwrap()),
        attention: AttentionView::Muted,
        looking: true,
        busy: true,
    }
}

#[test]
fn server_builds_a_term_update() {
    let style = Style {
        fg: Color::Indexed(3),
        bg: Color::Rgb(1, 2, 3),
        flags: flags::BOLD,
    };
    let row = EncodedRow {
        index: 0,
        runs: vec![Run {
            style,
            text: "x".into(),
        }],
        zerowidth: vec![(0, "\u{301}".into())],
    };
    let update = TermUpdate {
        term: TerminalId(3),
        seq: 1,
        cols: 80,
        rows: 1,
        changed: vec![row],
        full: true,
        cursor: CursorView {
            row: 0,
            col: 1,
            visible: true,
            shape: CursorShape::Underline,
        },
        modes: Modes {
            app_cursor: true,
            app_keypad: false,
            bracketed_paste: true,
            alt_screen: true,
            mouse: MouseMode::Click,
            sgr_mouse: true,
            focus_events: false,
        },
        display_offset: 0,
        history: 10,
        epoch: 0,
        scrolled: 0,
        row_starts: vec![pos(4, 0)],
        oldest: pos(0, 0),
    };
    let msg = ServerMsg::TermUpdate(update);
    assert!(jetty_protocol::validate_server_msg(&msg).is_ok());
    round_trip(&msg);
}

#[test]
fn server_builds_a_workspace_and_its_list() {
    let workspace = WorkspaceView {
        id: WorkspaceId(7),
        name: "jetty".into(),
        tabs: [TabView {
            id: TabId(1),
            title: "zsh".into(),
            layout: LayoutView {
                nodes: [LayoutNode::Leaf(TerminalId(9))].into(),
            },
            focused: TerminalId(9),
            status: StatusView::Working,
        }]
        .into(),
        active_tab: 0,
        scratch: Some(ScratchView {
            term: TerminalId(10),
            shown: true,
        }),
        terminals: [terminal_view(9), terminal_view(10)].into(),
        repo: Some(jetty_protocol::WirePath::new("/r/.git").unwrap()),
    };
    let summary = WorkspaceSummary {
        id: WorkspaceId(7),
        name: "jetty".into(),
        shown: true,
        repo: None,
        tabs: 1,
    };
    for msg in [
        ServerMsg::Workspace(workspace),
        ServerMsg::Workspaces([summary].into()),
    ] {
        assert!(jetty_protocol::validate_server_msg(&msg).is_ok(), "{msg:?}");
        round_trip(&msg);
    }
}

#[test]
fn server_builds_the_overview() {
    let view = OverviewView {
        workspaces: [OverviewWorkspace {
            id: WorkspaceId(7),
            name: "jetty".into(),
            window: Some(WindowId(2)),
            detached_at_unix: None,
            active_tab: 0,
            tabs: [OverviewTab {
                id: TabId(1),
                title: "zsh".into(),
                status: StatusView::NeedsYou,
                terminals: [overview_terminal(4)].into(),
            }]
            .into(),
            scratch_terminal: Some(overview_terminal(5)),
        }]
        .into(),
        desktop: DesktopServicesView {
            checked: true,
            tray_host: true,
            notification_service: false,
        },
    };
    let msg = ServerMsg::Overview(view);
    assert!(jetty_protocol::validate_server_msg(&msg).is_ok());
    round_trip(&msg);
}

#[test]
fn server_builds_activity_consent_notifications_and_sessions() {
    let msgs = [
        ServerMsg::Activity {
            term: TerminalId(1),
            reset: false,
            entries: [ActivityEntryView {
                id: 1,
                command: "make".into(),
                state: EntryStateView::Failed { exit: Some(2) },
                started_unix_ms: Some(1),
                duration_ms: Some(2),
                output_bytes: 3,
                output_truncated: false,
            }]
            .into(),
        },
        ServerMsg::ConsentRequest(ConsentView {
            adapter: "claude-code".into(),
            agent_name: "Claude Code".into(),
            path: "/home/u/.claude/settings.json".into(),
            addition: "{}".into(),
        }),
        ServerMsg::TerminalNotification(NotificationView {
            term: TerminalId(1),
            source: NotifySourceView::Osc99,
            title: Some("done".into()),
            body: "built".into(),
            urgency: Some(UrgencyView::Critical),
            occasion: Some(OccasionView::Unfocused),
        }),
        ServerMsg::ClosedSessions(
            [SessionView {
                id: SessionId(1),
                title: "zsh".into(),
                cwd: Some(jetty_protocol::WirePath::new("/home").unwrap()),
                last_command: Some("make".into()),
                profile: None,
            }]
            .into(),
        ),
    ];
    for msg in &msgs {
        assert!(jetty_protocol::validate_server_msg(msg).is_ok(), "{msg:?}");
        round_trip(msg);
    }
}

#[test]
fn client_builds_an_attach_with_a_launch_and_its_env() {
    let spec = LaunchSpec {
        profile: "Claude Code here".into(),
        command: vec!["claude".into()],
        cwd: LaunchCwd::FromTerminal(TerminalId(4)),
        env: vec![("A".into(), "b".into())],
        shell_integration: true,
        agent: Some("claude-code".into()),
    };
    let env = ClientEnv {
        display: Some(":0".into()),
        wayland_display: Some("wayland-1".into()),
        ssh_auth_sock: Some("/run/user/1000/ssh-agent.socket".into()),
        session_bus: Some("unix:path=/run/user/1000/bus".into()),
    };
    let msgs = [
        ClientMsg::Attach {
            to: AttachTo::NewWorkspace {
                cwd_from: Some(TerminalId(9)),
                name: Some("release prep".into()),
            },
            launch: Some(spec.clone()),
            env: Box::new(env),
        },
        ClientMsg::Launch {
            spec,
            place: LaunchPlace::NewTab,
        },
        ClientMsg::SetPrefs(ClientPrefs {
            window_mode: WindowModeView::Switcher,
            auto_workspace_per_repo: true,
        }),
    ];
    for msg in &msgs {
        assert!(jetty_protocol::validate_client_msg(msg).is_ok(), "{msg:?}");
        round_trip(msg);
    }
}

#[test]
fn client_builds_keys_mice_selections_and_searches() {
    let range = PosRange {
        start: pos(4, 2),
        end: pos(4, 9),
    };
    let msgs = [
        ClientMsg::Key {
            term: TerminalId(1),
            event: KeyEvent {
                key: KeyCode::Named(KeyName::Enter),
                mods: 1,
                kind: KeyKind::Repeat,
                text: "\r".into(),
                shifted: Some('A'),
                base_layout: Some('a'),
            },
        },
        ClientMsg::Mouse {
            term: TerminalId(1),
            event: MouseEvent {
                kind: MouseKind::Press,
                button: 2,
                col: 3,
                row: 4,
                mods: 4,
            },
        },
        ClientMsg::SelectRange {
            term: TerminalId(1),
            range,
            block: false,
        },
        ClientMsg::Search {
            term: TerminalId(1),
            request: 1,
            query: SearchQuery {
                pattern: "a+".into(),
                kind: PatternKind::Regex,
                case: CaseMode::Insensitive,
                from: pos(4, 0),
                direction: Direction::Forward,
            },
        },
    ];
    for msg in &msgs {
        assert!(jetty_protocol::validate_client_msg(msg).is_ok(), "{msg:?}");
        round_trip(msg);
    }
}

#[test]
fn link_types_are_constructible() {
    let at = Pos::new(ScreenView::Primary, 4, 2);
    let link = ServerMsg::Link {
        term: TerminalId::from(1),
        request: 1,
        link: Some(LinkView::new(
            vec![PosRange::new(at, at)],
            LinkTargetView::File {
                path: "/a".into(),
                line: Some(1),
                col: Some(2),
            },
        )),
    };
    assert!(jetty_protocol::validate_server_msg(&link).is_ok());
    let ask = ClientMsg::LinkAt {
        term: TerminalId::from(1),
        request: 1,
        at,
    };
    assert!(jetty_protocol::validate_client_msg(&ask).is_ok());
}

#[test]
fn defaults_are_the_documented_ones() {
    assert_eq!(AttachTo::default(), AttachTo::Default);
    assert_eq!(LaunchPlace::default(), LaunchPlace::NewTab);
    assert_eq!(
        jetty_protocol::OverviewRequest::default(),
        jetty_protocol::OverviewRequest::Show
    );
    assert_eq!(AttentionView::default(), AttentionView::Normal);
    assert_eq!(ClientPrefs::default().window_mode, WindowModeView::Window);
    assert_eq!(
        ClientEnv::default(),
        ClientEnv {
            display: None,
            wayland_display: None,
            ssh_auth_sock: None,
            session_bus: None,
        }
    );
}
