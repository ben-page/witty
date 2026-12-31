//! Proves another crate builds every wire struct with a struct literal that names each field, so a new field is a
//! compile error at every builder.
#![allow(clippy::unwrap_used)]

use witty_protocol::{
    ActivityEntryView, AgentView, AttachTo, AttentionView, BranchView, CaseMode, ClientEnv,
    ClientMsg, ClientPrefs, Color, ConsentView, ContextView, CrashProtectionOffView, CursorShape,
    CursorView, DesktopServicesView, Direction, EncodedRow, EntryStateView, KeyCode, KeyEvent,
    KeyKind, KeyName, LaunchCwd, LaunchPlace, LaunchSpec, LayoutNode, LayoutView, LinkTargetView,
    LinkView, Modes, MouseEvent, MouseKind, MouseMode, NotificationView, NotifySourceView,
    OccasionView, OverviewTab, OverviewTerminal, OverviewView, OverviewWorkspace, PatternKind, Pos,
    PosRange, Run, ScratchView, ScreenView, SearchFrom, SearchQuery, ServerMsg, SessionId,
    SessionView, StatusView, Style, TabId, TabView, TermUpdate, TerminalId, TerminalView,
    UrgencyView, WindowId, WindowModeView, WorkspaceId, WorkspaceSummary, WorkspaceView, flags,
};

/// Encodes `msg`, decodes it again and checks it survives unchanged.
fn round_trip<T>(msg: &T)
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    let mut wire = Vec::new();
    witty_protocol::write_msg(&mut wire, msg).unwrap();
    let back: T = witty_protocol::FrameReader::new(wire.as_slice())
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
        title: witty_protocol::WireName::cut("zsh"),
        context: Some(ContextView {
            repo: witty_protocol::WirePath::new("/r/.git").unwrap(),
            repo_name: witty_protocol::WireName::cut("r"),
            worktree: Some(witty_protocol::WirePath::new("/r/wt").unwrap()),
            branch: BranchView::Detached(witty_protocol::WireName::cut("abc1234")),
        }),
        status: StatusView::NeedsYou,
        status_msg: Some(witty_protocol::WireText::cut("waiting")),
        progress: Some(witty_protocol::ProgressView::Running(Some(0))),
        agent: Some(AgentView {
            adapter: witty_protocol::WireText::cut("claude-code"),
            name: witty_protocol::WireName::cut("Claude Code"),
            icon: Some([[1, 2, 3, 4]; 8]),
            title: Some(witty_protocol::WireName::cut("fixing")),
            session_id: Some(witty_protocol::WireText::cut("s1")),
            messages: witty_protocol::MessagesView {
                count: 2,
                state: witty_protocol::MessagesStateView::On,
                asking: Some(witty_protocol::WireName::cut("Price API")),
                question: 1,
            },
        }),
        profile: Some(witty_protocol::WireName::cut("Claude Code here")),
        cwd: None,
        held_command: Some(witty_protocol::WireText::cut("make")),
        place: Some(witty_protocol::PlaceView {
            label: witty_protocol::WireName::cut("build-box"),
            heading: witty_protocol::WireName::cut("build-box"),
        }),
    }
}

fn overview_terminal(id: u64) -> OverviewTerminal {
    OverviewTerminal {
        view: terminal_view(id),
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
        underline_color: Color::Default,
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
        viewport_offset: 0,
        history: 10,
        row_starts: Some(vec![pos(4, 0)]),
        oldest: pos(0, 0),
        images: None,
        colors: None,
        failed_rows: Some(vec![0]),
    };
    let msg = ServerMsg::TermUpdate(update);
    assert!(witty_protocol::validate_server_msg(&msg).is_ok());
    round_trip(&msg);
}

#[test]
fn server_builds_a_workspace_and_its_list() {
    let workspace = WorkspaceView {
        id: WorkspaceId(7),
        name: witty_protocol::WireName::cut("witty"),
        tabs: [TabView {
            layers: witty_protocol::WireVec::default(),
            id: TabId(1),
            title: witty_protocol::WireName::cut("zsh"),
            content: witty_protocol::TabContentView::Terminals {
                layout: LayoutView {
                    nodes: [LayoutNode::Leaf(TerminalId(9))].into(),
                },
                focused: TerminalId(9),
            },
            status: StatusView::Working,
            custom_title: false,
        }]
        .into(),
        active_tab: 0,
        scratch: Some(ScratchView {
            term: TerminalId(10),
            shown: true,
        }),
        terminals: [terminal_view(9), terminal_view(10)].into(),
        resize_after_return: [TerminalId(9)].into(),
        repo: Some(witty_protocol::WirePath::new("/r/.git").unwrap()),
    };
    let summary = WorkspaceSummary {
        directory: witty_protocol::WirePath::new("/r"),
        id: WorkspaceId(7),
        name: witty_protocol::WireName::cut("witty"),
        shown: true,
        owner: None,
        has_git: false,
        needs_you: 0,
        repo: None,
        tabs: 1,
    };
    for msg in [
        ServerMsg::Workspace(workspace),
        ServerMsg::Workspaces([summary].into()),
    ] {
        assert!(witty_protocol::validate_server_msg(&msg).is_ok(), "{msg:?}");
        round_trip(&msg);
    }
}

#[test]
fn server_builds_the_overview() {
    let view = OverviewView {
        workspaces: [OverviewWorkspace {
            id: WorkspaceId(7),
            name: witty_protocol::WireName::cut("witty"),
            window: Some(WindowId(2)),
            detached_at_unix: None,
            active_tab: 0,
            tabs: [OverviewTab {
                id: TabId(1),
                title: witty_protocol::WireName::cut("zsh"),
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
        truncated: false,
        crash_protection_off: Some(CrashProtectionOffView::NoKeeper),
    };
    let msg = ServerMsg::Overview(view);
    assert!(witty_protocol::validate_server_msg(&msg).is_ok());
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
                command: witty_protocol::WireText::cut("make"),
                state: EntryStateView::Failed { exit: Some(2) },
                started_unix_ms: Some(1),
                duration_ms: Some(2),
                output_bytes: 3,
                output_truncated: false,
            }]
            .into(),
        },
        ServerMsg::ConsentRequest(ConsentView {
            adapter: witty_protocol::WireText::cut("claude-code"),
            agent_name: witty_protocol::WireName::cut("Claude Code"),
            path: witty_protocol::WireText::cut("/home/u/.claude/settings.json"),
            addition: witty_protocol::WireText::cut("{}"),
            file_exists: true,
            summary: witty_protocol::WireText::cut("Witty can add hooks."),
            kind: witty_protocol::ConsentKindView::Messages {
                question: 1,
                command: witty_protocol::WireText::cut("claude mcp add witty"),
            },
        }),
        ServerMsg::TerminalNotification(NotificationView {
            term: TerminalId(1),
            source: NotifySourceView::Osc99,
            title: Some(witty_protocol::WireName::cut("done")),
            body: witty_protocol::WireChars::cut("built"),
            urgency: Some(UrgencyView::Critical),
            occasion: Some(OccasionView::Unfocused),
        }),
        ServerMsg::ClosedSessions(
            [SessionView {
                id: SessionId(1),
                title: witty_protocol::WireName::cut("zsh"),
                cwd: Some(witty_protocol::WirePath::new("/home").unwrap()),
                last_command: Some(witty_protocol::WireText::cut("make")),
                profile: None,
            }]
            .into(),
        ),
    ];
    for msg in &msgs {
        assert!(witty_protocol::validate_server_msg(msg).is_ok(), "{msg:?}");
        round_trip(msg);
    }
}

#[test]
fn client_builds_an_attach_with_a_launch_and_its_env() {
    let spec = LaunchSpec {
        profile: witty_protocol::WireName::cut("Claude Code here"),
        command: [witty_protocol::WireText::cut("claude")].into(),
        cwd: LaunchCwd::FromTerminal(TerminalId(4)),
        env: [(
            witty_protocol::WireText::cut("A"),
            witty_protocol::WireText::cut("b"),
        )]
        .into(),
        shell_integration: true,
        agent: Some(witty_protocol::WireText::cut("claude-code")),
    };
    let env = ClientEnv {
        display: Some(witty_protocol::WireText::cut(":0")),
        wayland_display: Some(witty_protocol::WireText::cut("wayland-1")),
        ssh_auth_sock: Some(witty_protocol::WireText::cut(
            "/run/user/1000/ssh-agent.socket",
        )),
        session_bus: Some(witty_protocol::WireText::cut(
            "unix:path=/run/user/1000/bus",
        )),
    };
    let msgs = [
        ClientMsg::Attach {
            to: AttachTo::NewWorkspace {
                cwd_from: Some(TerminalId(9)),
                name: Some(witty_protocol::WireName::cut("release prep")),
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
        assert!(witty_protocol::validate_client_msg(msg).is_ok(), "{msg:?}");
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
                text: witty_protocol::WireText::cut("\r"),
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
                pattern: witty_protocol::WireText::cut("a+"),
                kind: PatternKind::Regex,
                case: CaseMode::Insensitive,
                from: SearchFrom::At(pos(4, 0)),
                direction: Direction::Forward,
            },
        },
        ClientMsg::Search {
            term: TerminalId(1),
            request: 2,
            query: SearchQuery {
                pattern: witty_protocol::WireText::cut("a+"),
                kind: PatternKind::Literal,
                case: CaseMode::Smart,
                from: SearchFrom::Edge(ScreenView::Primary),
                direction: Direction::Backward,
            },
        },
    ];
    for msg in &msgs {
        assert!(witty_protocol::validate_client_msg(msg).is_ok(), "{msg:?}");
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
                path: witty_protocol::WireText::cut("/a"),
                line: Some(1),
                col: Some(2),
            },
        )),
    };
    assert!(witty_protocol::validate_server_msg(&link).is_ok());
    let ask = ClientMsg::LinkAt {
        term: TerminalId::from(1),
        request: 1,
        at,
    };
    assert!(witty_protocol::validate_client_msg(&ask).is_ok());
}

#[test]
fn defaults_are_the_documented_ones() {
    assert_eq!(AttachTo::default(), AttachTo::Default);
    assert_eq!(LaunchPlace::default(), LaunchPlace::NewTab);
    assert_eq!(
        witty_protocol::OverviewRequest::default(),
        witty_protocol::OverviewRequest::Show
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
