use super::*;
use crate::{ClientEnv, ClientMsg, LaunchSpec, ServerMsg};

fn term() -> crate::TerminalId {
    crate::TerminalId(1)
}

#[test]
fn validate_accepts_new_messages() {
    use crate::{AttachTo, TabId, WorkspaceId};
    for msg in [
        ClientMsg::Attach {
            to: AttachTo::Default,
            launch: None,
            env: Box::default(),
        },
        ClientMsg::Attach {
            to: AttachTo::Workspace(WorkspaceId(3)),
            launch: None,
            env: Box::default(),
        },
        ClientMsg::Attach {
            to: AttachTo::NewWorkspace {
                cwd_from: Some(crate::TerminalId(3)),
                name: Some("w".repeat(256)),
            },
            launch: None,
            env: Box::default(),
        },
        ClientMsg::MoveTabToNewWindow { tab: TabId(1) },
        ClientMsg::DropTabOutside { tab: TabId(1) },
        ClientMsg::ClaimDroppedTab {
            tab: TabId(1),
            index: Some(u32::MAX),
        },
        ClientMsg::ClaimDroppedTab {
            tab: TabId(1),
            index: None,
        },
        ClientMsg::ToggleScratch,
        ClientMsg::PromoteScratch,
        ClientMsg::PromotePane {
            term: crate::TerminalId(3),
        },
    ] {
        assert!(validate_client_msg(&msg).is_ok(), "{msg:?}");
    }
}

#[test]
fn workspace_rename_cap_enforced() {
    use crate::{AttachTo, WorkspaceId};
    let rename = |n: usize| ClientMsg::RenameWorkspace {
        workspace: WorkspaceId(1),
        name: "\u{e9}".repeat(n),
    };
    assert!(validate_client_msg(&rename(256)).is_ok());
    assert!(validate_client_msg(&rename(257)).is_err());
    // A new workspace's name, by attach or by switch, has the same cap.
    let new = |n: usize| AttachTo::NewWorkspace {
        cwd_from: None,
        name: Some("\u{e9}".repeat(n)),
    };
    let attach = |n: usize| ClientMsg::Attach {
        to: new(n),
        launch: None,
        env: Box::default(),
    };
    let switch = |n: usize| ClientMsg::SwitchWorkspace {
        to: new(n),
        launch: None,
    };
    assert!(validate_client_msg(&attach(256)).is_ok());
    assert!(validate_client_msg(&attach(257)).is_err());
    assert!(validate_client_msg(&switch(256)).is_ok());
    assert!(validate_client_msg(&switch(257)).is_err());
}

#[test]
fn switch_workspace_launch_is_validated() {
    use crate::AttachTo;
    let spec = LaunchSpec {
        profile: "p".repeat(257),
        ..LaunchSpec::default()
    };
    let msg = ClientMsg::SwitchWorkspace {
        to: AttachTo::Default,
        launch: Some(spec),
    };
    assert!(validate_client_msg(&msg).is_err());
}

#[test]
fn validate_rejects_oversized() {
    let resize = ClientMsg::Resize {
        term: term(),
        cols: 2000,
        rows: 10,
    };
    assert!(validate_client_msg(&resize).is_err());
    let input = ClientMsg::Input {
        term: term(),
        bytes: vec![0; 2 * 1024 * 1024],
    };
    assert!(validate_client_msg(&input).is_err());
    let paste = ClientMsg::Paste {
        term: term(),
        text: "x".repeat(11 * 1024 * 1024),
    };
    assert!(validate_client_msg(&paste).is_err());
}

fn key_msg(event: crate::KeyEvent) -> ClientMsg {
    ClientMsg::Key {
        term: term(),
        event,
    }
}

fn key_with_text(len: usize) -> ClientMsg {
    let mut event = crate::KeyEvent::new(crate::KeyCode::Char('a'), crate::KeyKind::Press);
    event.text = "x".repeat(len);
    key_msg(event)
}

#[test]
fn key_text_over_the_cap_is_refused() {
    assert!(validate_client_msg(&key_with_text(MAX_KEY_TEXT)).is_ok());
    assert_eq!(
        validate_client_msg(&key_with_text(MAX_KEY_TEXT + 1)),
        Err(CapError::TooLarge {
            field: "key text",
            limit: MAX_KEY_TEXT,
            actual: MAX_KEY_TEXT + 1
        })
    );
}

#[test]
fn f_key_out_of_range_is_refused() {
    let f = |n| {
        key_msg(crate::KeyEvent::new(
            crate::KeyCode::Named(crate::KeyName::F(n)),
            crate::KeyKind::Press,
        ))
    };
    assert!(validate_client_msg(&f(1)).is_ok());
    assert!(validate_client_msg(&f(35)).is_ok());
    assert!(validate_client_msg(&f(0)).is_err());
    assert!(validate_client_msg(&f(36)).is_err());
}

#[test]
fn text_over_max_input_is_refused() {
    let text = |len| ClientMsg::Text {
        term: term(),
        text: "x".repeat(len),
    };
    assert!(validate_client_msg(&text(MAX_INPUT)).is_ok());
    assert!(validate_client_msg(&text(MAX_INPUT + 1)).is_err());
}

#[test]
fn word_chars_over_the_cap_is_refused() {
    let span = |len| ClientMsg::Span {
        term: term(),
        request: 1,
        at: crate::Pos::default(),
        kind: crate::SpanKind::Word,
        word_chars: "x".repeat(len),
    };
    assert!(validate_client_msg(&span(MAX_WORD_CHARS)).is_ok());
    assert!(validate_client_msg(&span(MAX_WORD_CHARS + 1)).is_err());
}

#[test]
fn search_pattern_over_the_cap_is_refused() {
    let search = |len| ClientMsg::Search {
        term: term(),
        request: 1,
        query: crate::SearchQuery::new("x".repeat(len), crate::Pos::default()),
    };
    assert!(validate_client_msg(&search(MAX_SEARCH_PATTERN)).is_ok());
    assert!(validate_client_msg(&search(MAX_SEARCH_PATTERN + 1)).is_err());
}

#[test]
fn validate_rejects_long_visible_search_pattern() {
    let search = |len| ClientMsg::SearchVisible {
        term: term(),
        request: 1,
        query: crate::SearchQuery::new("x".repeat(len), crate::Pos::default()),
        within: crate::PosRange::default(),
    };
    assert!(validate_client_msg(&search(MAX_SEARCH_PATTERN)).is_ok());
    assert!(validate_client_msg(&search(MAX_SEARCH_PATTERN + 1)).is_err());
}

#[test]
fn row_starts_must_match_rows() {
    let update = |starts: usize| {
        ServerMsg::TermUpdate(crate::TermUpdate {
            cols: 80,
            rows: 3,
            row_starts: vec![crate::Pos::default(); starts],
            ..crate::TermUpdate::default()
        })
    };
    assert!(validate_server_msg(&update(3)).is_ok());
    assert_eq!(
        validate_server_msg(&update(2)),
        Err(CapError::CountMismatch {
            field: "row starts",
            expected: 3,
            actual: 2
        })
    );
    assert!(validate_server_msg(&update(4)).is_err());
}

#[test]
fn validate_server_rejects_bad_update() {
    use crate::{EncodedRow, TermUpdate};
    let mut u = TermUpdate {
        cols: 80,
        rows: 24,
        row_starts: vec![crate::Pos::default(); 24],
        ..TermUpdate::default()
    };
    assert!(validate_server_msg(&ServerMsg::TermUpdate(u.clone())).is_ok());
    let row = EncodedRow {
        index: 24,
        ..EncodedRow::default()
    };
    u.changed.push(row);
    assert!(validate_server_msg(&ServerMsg::TermUpdate(u.clone())).is_err());
    u.changed.clear();
    u.rows = 0;
    u.row_starts.clear();
    assert!(validate_server_msg(&ServerMsg::TermUpdate(u.clone())).is_err());
    u.rows = 2000;
    assert!(validate_server_msg(&ServerMsg::TermUpdate(u.clone())).is_err());
    u.rows = 1;
    u.changed = vec![EncodedRow::default(), EncodedRow::default()];
    assert!(validate_server_msg(&ServerMsg::TermUpdate(u)).is_err());
}

#[test]
fn validate_accepts_limits_and_rejects_the_rest() {
    let ok = |cols, rows| {
        validate_client_msg(&ClientMsg::Resize {
            term: term(),
            cols,
            rows,
        })
    };
    assert!(ok(1, 1).is_ok());
    assert!(ok(MAX_DIM, MAX_DIM).is_ok());
    assert!(ok(0, 10).is_err());
    assert!(ok(10, 0).is_err());
    assert!(ok(MAX_DIM + 1, 10).is_err());

    let title = |n| {
        validate_client_msg(&ClientMsg::RenameTab {
            tab: crate::TabId(1),
            title: Some("é".repeat(n)),
        })
    };
    assert!(title(MAX_TITLE).is_ok());
    assert!(title(MAX_TITLE + 1).is_err());

    let hello = |n| {
        validate_client_msg(&ClientMsg::Hello {
            proto: 1,
            client_version: "v".repeat(n),
        })
    };
    assert!(hello(64).is_ok());
    assert!(hello(65).is_err());

    assert!(validate_client_msg(&ClientMsg::Pace { refresh_hz: 0.0 }).is_err());
    assert!(
        validate_client_msg(&ClientMsg::Pace {
            refresh_hz: f32::NAN
        })
        .is_err()
    );
    assert!(validate_client_msg(&ClientMsg::Pace { refresh_hz: 60.0 }).is_ok());
    let done = |draw_ms| validate_client_msg(&ClientMsg::FrameDone { seq: 1, draw_ms });
    assert!(done(f32::INFINITY).is_err());
    assert!(done(2.5).is_ok());

    let ratio = |ratio| {
        validate_client_msg(&ClientMsg::SetRatio {
            tab: crate::TabId(1),
            a: term(),
            b: crate::TerminalId(2),
            ratio,
        })
    };
    assert!(ratio(0.3).is_ok());
    assert!(ratio(7.0).is_ok(), "out of range is clamped, not rejected");
    assert!(ratio(f32::NAN).is_err());
    assert!(ratio(f32::INFINITY).is_err());
}

fn spec_at_limits() -> crate::LaunchSpec {
    crate::LaunchSpec {
        profile: "p".repeat(MAX_TITLE),
        command: vec!["a".repeat(MAX_ARG); MAX_ARGS],
        cwd: crate::LaunchCwd::Path("/".repeat(MAX_ARG)),
        env: vec![("K".repeat(MAX_ARG), "v".repeat(MAX_ARG)); MAX_ENV],
        shell_integration: true,
        agent: Some("a".repeat(MAX_AGENT_ID)),
    }
}

fn launch(spec: crate::LaunchSpec) -> ClientMsg {
    ClientMsg::Launch {
        spec,
        place: crate::LaunchPlace::NewTab,
    }
}

fn attach(spec: crate::LaunchSpec) -> ClientMsg {
    ClientMsg::Attach {
        to: crate::AttachTo::Default,
        launch: Some(spec),
        env: Box::default(),
    }
}

type Hurt = Box<dyn Fn(&mut crate::LaunchSpec)>;

#[test]
fn launch_caps_reject_hostile_specs() {
    let hostile: Vec<(&str, Hurt)> = vec![
        (
            "257 args",
            Box::new(|s| s.command = vec!["a".into(); MAX_ARGS + 1]),
        ),
        (
            "long arg",
            Box::new(|s| s.command = vec!["a".repeat(MAX_ARG + 1)]),
        ),
        ("NUL arg", Box::new(|s| s.command = vec!["a\0b".into()])),
        (
            "env key with =",
            Box::new(|s| s.env = vec![("A=B".into(), "v".into())]),
        ),
        (
            "empty env key",
            Box::new(|s| s.env = vec![(String::new(), "v".into())]),
        ),
        (
            "257 env pairs",
            Box::new(|s| s.env = vec![("A".into(), "b".into()); MAX_ENV + 1]),
        ),
        (
            "long env key",
            Box::new(|s| s.env = vec![("K".repeat(MAX_ARG + 1), "v".into())]),
        ),
        (
            "long env value",
            Box::new(|s| s.env = vec![("K".into(), "v".repeat(MAX_ARG + 1))]),
        ),
        (
            "NUL env value",
            Box::new(|s| s.env = vec![("K".into(), "v\0".into())]),
        ),
        (
            "NUL env key",
            Box::new(|s| s.env = vec![("K\0".into(), "v".into())]),
        ),
        (
            "long profile",
            Box::new(|s| s.profile = "p".repeat(MAX_TITLE + 1)),
        ),
        ("NUL profile", Box::new(|s| s.profile = "p\0".into())),
        (
            "long agent",
            Box::new(|s| s.agent = Some("a".repeat(MAX_AGENT_ID + 1))),
        ),
        ("NUL agent", Box::new(|s| s.agent = Some("a\0".into()))),
        (
            "NUL path",
            Box::new(|s| s.cwd = crate::LaunchCwd::Path("/a\0".into())),
        ),
        (
            "long path",
            Box::new(|s| s.cwd = crate::LaunchCwd::Path("/".repeat(MAX_ARG + 1))),
        ),
    ];
    for (name, hurt) in &hostile {
        let mut spec = crate::LaunchSpec::default();
        hurt(&mut spec);
        assert!(
            validate_client_msg(&launch(spec.clone())).is_err(),
            "Launch: {name}"
        );
        assert!(
            validate_client_msg(&attach(spec)).is_err(),
            "Attach: {name}"
        );
    }
    let ok = spec_at_limits();
    assert!(validate_client_msg(&launch(ok.clone())).is_ok());
    assert!(validate_client_msg(&attach(ok)).is_ok());
}

#[test]
fn a_terminal_profile_with_a_nul_is_refused() {
    let view = |profile: &'static str| {
        let t = crate::TerminalView {
            profile: Some(profile.into()),
            ..Default::default()
        };
        validate_server_msg(&ServerMsg::Workspace(crate::WorkspaceView {
            terminals: [t].into(),
            ..Default::default()
        }))
    };
    assert!(view("p").is_ok());
    assert_eq!(view("p\0"), Err(CapError::BadText { field: "profile" }));
}

#[test]
fn adapter_id_cap_enforced_on_client_consent() {
    let consent = |n| {
        validate_client_msg(&ClientMsg::Consent {
            adapter: "a".repeat(n),
            choice: crate::ConsentChoice::Add,
        })
    };
    assert!(consent(MAX_AGENT_ID).is_ok());
    assert!(consent(MAX_AGENT_ID + 1).is_err());
}

#[test]
fn reopen_launch_is_validated_like_launch() {
    let reopen = |launch| {
        validate_client_msg(&ClientMsg::ReopenClosed {
            session: crate::SessionId(1),
            rerun: false,
            launch,
        })
    };
    assert!(reopen(None).is_ok());
    assert!(reopen(Some(spec_at_limits())).is_ok());
    let bad = crate::LaunchSpec {
        command: vec!["a\0b".into()],
        ..Default::default()
    };
    assert!(reopen(Some(bad)).is_err());
    let long = crate::LaunchSpec {
        profile: "p".repeat(MAX_TITLE + 1),
        ..Default::default()
    };
    assert!(reopen(Some(long)).is_err());
}

fn token_msgs(token: String) -> [ClientMsg; 4] {
    [
        ClientMsg::Attach {
            to: crate::AttachTo::Handoff {
                request: crate::HandoffRequest::Raise,
                activation_token: Some(token.clone()),
            },
            launch: None,
            env: Box::default(),
        },
        ClientMsg::Reveal {
            term: term(),
            activation_token: Some(token.clone()),
        },
        ClientMsg::RaiseWorkspace {
            workspace: crate::WorkspaceId(7),
            activation_token: Some(token.clone()),
        },
        ClientMsg::ShowOverview {
            activation_token: Some(token),
            request: crate::OverviewRequest::Show,
        },
    ]
}

/// An `Attach` whose `env` holds `value` in each of its four variables, one at a time, with the
/// variable's name.
fn env_attaches(value: &str) -> Vec<(&'static str, ClientMsg)> {
    let with = |set: fn(&mut ClientEnv, String)| {
        let mut env = ClientEnv::default();
        set(&mut env, value.to_owned());
        ClientMsg::Attach {
            to: crate::AttachTo::Default,
            launch: None,
            env: Box::new(env),
        }
    };
    vec![
        ("display", with(|e, v| e.display = Some(v))),
        ("wayland_display", with(|e, v| e.wayland_display = Some(v))),
        ("ssh_auth_sock", with(|e, v| e.ssh_auth_sock = Some(v))),
        ("session_bus", with(|e, v| e.session_bus = Some(v))),
    ]
}

#[test]
fn client_env_accepts_none_and_values_up_to_the_cap() {
    let none = ClientMsg::Attach {
        to: crate::AttachTo::Default,
        launch: None,
        env: Box::default(),
    };
    assert!(validate_client_msg(&none).is_ok());
    for (field, msg) in env_attaches(&"a".repeat(MAX_ARG)) {
        assert!(validate_client_msg(&msg).is_ok(), "{field}");
    }
}

#[test]
fn client_env_values_over_the_cap_are_refused() {
    for (field, msg) in env_attaches(&"a".repeat(MAX_ARG + 1)) {
        assert!(
            matches!(validate_client_msg(&msg), Err(CapError::TooLarge { .. })),
            "{field}"
        );
    }
}

#[test]
fn client_env_empty_values_are_refused() {
    for (field, msg) in env_attaches("") {
        assert!(
            matches!(validate_client_msg(&msg), Err(CapError::BadText { .. })),
            "{field}"
        );
    }
}

#[test]
fn client_env_values_with_a_nul_are_refused() {
    for (field, msg) in env_attaches("unix:path=/a\0b") {
        assert!(
            matches!(validate_client_msg(&msg), Err(CapError::BadText { .. })),
            "{field}"
        );
    }
}

#[test]
fn activation_token_cap_and_charset() {
    for m in token_msgs("a".repeat(MAX_ACTIVATION_TOKEN)) {
        assert!(validate_client_msg(&m).is_ok(), "{m:?}");
    }
    for bad in [
        "a".repeat(MAX_ACTIVATION_TOKEN + 1),
        "a b".into(),
        "a\nb".into(),
        "caf\u{e9}".into(),
    ] {
        for m in token_msgs(bad) {
            assert!(validate_client_msg(&m).is_err(), "{m:?}");
        }
    }
    let raise = |t: &'static str| ServerMsg::Raise {
        activation_token: Some(t.into()),
    };
    assert!(validate_server_msg(&raise("a")).is_ok());
    assert!(validate_server_msg(&raise("a b")).is_err());
    assert!(validate_server_msg(&raise("a\n")).is_err());
    assert!(valid_activation_token(
        &"~!".repeat(MAX_ACTIVATION_TOKEN / 2)
    ));
    for bad in [
        "a".repeat(MAX_ACTIVATION_TOKEN + 1),
        "a b".into(),
        "\x7f".into(),
        "caf\u{e9}".into(),
    ] {
        assert!(!valid_activation_token(&bad), "{bad:?}");
    }
    assert!(
        validate_server_msg(&ServerMsg::Raise {
            activation_token: None
        })
        .is_ok()
    );
}

fn overview_of(workspaces: Vec<crate::OverviewWorkspace>) -> ServerMsg {
    ServerMsg::Overview(crate::OverviewView {
        workspaces: crate::WireVec::try_new(workspaces).expect("within the workspace cap"),
        ..Default::default()
    })
}

/// A workspace of one tab of `terminals` terminals, and a scratch terminal when `scratch`.
fn overview_workspace(terminals: usize, scratch: bool) -> crate::OverviewWorkspace {
    let t = crate::OverviewTerminal::default();
    crate::OverviewWorkspace {
        tabs: [crate::OverviewTab {
            terminals: crate::WireVec::try_new(vec![t.clone(); terminals]).expect("within the cap"),
            ..Default::default()
        }]
        .into(),
        scratch_terminal: scratch.then_some(t),
        ..Default::default()
    }
}

#[test]
fn overview_totals_are_capped_across_workspaces() {
    let half = MAX_OVERVIEW_TERMINALS / 2;
    // Terminals: the scratch terminals count, across every workspace.
    let split = |scratch| {
        overview_of(vec![
            overview_workspace(half, scratch),
            overview_workspace(half, false),
        ])
    };
    assert!(validate_server_msg(&split(false)).is_ok());
    assert!(validate_server_msg(&split(true)).is_err());
    // Tabs: a full workspace, and a second whose one tab is over the cap across the two.
    let full = crate::OverviewWorkspace {
        tabs: crate::WireVec::try_new(vec![crate::OverviewTab::default(); MAX_OVERVIEW_TERMINALS])
            .expect("within the cap"),
        ..Default::default()
    };
    let tabs =
        |more| overview_of([vec![full.clone()], vec![overview_workspace(0, false); more]].concat());
    assert!(validate_server_msg(&tabs(0)).is_ok());
    assert_eq!(
        validate_server_msg(&tabs(1)),
        Err(CapError::TooLarge {
            field: "overview tabs",
            limit: MAX_OVERVIEW_TERMINALS,
            actual: MAX_OVERVIEW_TERMINALS + 1,
        })
    );
    // A NUL profile in an Overview terminal is refused as in a workspace view.
    let mut nul = overview_workspace(1, false);
    nul.tabs[0].terminals[0].view.profile = Some("p\0".into());
    assert!(validate_server_msg(&overview_of(vec![nul])).is_err());
}

#[test]
fn desktop_hint_cap() {
    let hint = |n: usize| ClientMsg::DesktopServices {
        tray_host: false,
        notification_service: true,
        hint: Some("h".repeat(n)),
    };
    assert!(validate_client_msg(&hint(MAX_DESKTOP_HINT)).is_ok());
    assert!(validate_client_msg(&hint(MAX_DESKTOP_HINT + 1)).is_err());
}

/// A display name at its cap in four-byte characters: the most bytes a `WireName` holds.
fn widest_name() -> crate::WireName {
    crate::WireName::try_new("🦀".repeat(MAX_TITLE)).expect("at the cap")
}

fn longest_path() -> crate::WirePath {
    crate::WirePath::new("p".repeat(MAX_ARG)).expect("at the cap")
}

fn text_at<const N: usize>() -> crate::WireText<N> {
    crate::WireText::try_new("t".repeat(N)).expect("at the cap")
}

/// A terminal view with every field at its widest.
fn widest_terminal_view() -> crate::TerminalView {
    crate::TerminalView {
        id: crate::TerminalId(u64::MAX),
        context: Some(crate::ContextView {
            repo: longest_path(),
            repo_name: widest_name(),
            worktree: Some(longest_path()),
            branch: crate::BranchView::Named(widest_name()),
        }),
        status: crate::StatusView::NeedsYou,
        status_msg: Some(text_at()),
        agent: Some(crate::AgentView {
            adapter: text_at(),
            name: widest_name(),
            title: Some(widest_name()),
            session_id: Some(text_at()),
        }),
        profile: Some(widest_name()),
        held_command: Some(text_at()),
    }
}

/// `msg` framed and read back as a client reads it; its body's length.
fn framed_len(msg: &ServerMsg) -> usize {
    let mut frame = Vec::new();
    crate::write_msg(&mut frame, msg).expect("fits the frame cap");
    let got: ServerMsg = crate::FrameReader::new(frame.as_slice())
        .read_msg()
        .expect("decodes")
        .expect("one frame");
    assert_eq!(validate_server_msg(&got), Ok(()));
    frame.len() - 4
}

#[test]
fn the_largest_server_views_fit_the_frame() {
    // The Overview at every cap at once: as many workspaces, tabs and terminals as it may carry, every text widest.
    let terminal = crate::OverviewTerminal {
        view: widest_terminal_view(),
        title: widest_name(),
        cwd: Some(longest_path()),
        attention: crate::AttentionView::Watched,
        looking: true,
        busy: true,
    };
    let tab = crate::OverviewTab {
        id: crate::TabId(u64::MAX),
        title: widest_name(),
        status: crate::StatusView::NeedsYou,
        terminals: [terminal].into(),
    };
    // As many workspaces as the Overview carries, sharing out the tabs (one terminal each) evenly.
    let workspaces = MAX_OVERVIEW_TERMINALS.min(MAX_WORKSPACES);
    let tabs = MAX_OVERVIEW_TERMINALS / workspaces;
    assert_eq!(tabs * workspaces, MAX_OVERVIEW_TERMINALS);
    let workspace = crate::OverviewWorkspace {
        id: crate::WorkspaceId(u64::MAX),
        name: widest_name(),
        window: Some(crate::WindowId(u64::MAX)),
        detached_at_unix: Some(u64::MAX),
        active_tab: u32::MAX,
        tabs: crate::WireVec::try_new(vec![tab; tabs]).expect("within the tab cap"),
        scratch_terminal: None,
    };
    let overview = ServerMsg::Overview(crate::OverviewView {
        workspaces: crate::WireVec::try_new(vec![workspace; workspaces])
            .expect("within the workspace cap"),
        desktop: crate::DesktopServicesView::default(),
    });
    let len = framed_len(&overview);
    assert!(len <= MAX_FRAME, "the Overview is {len} bytes");

    // The workspace view at every cap: as many tabs and terminals as it may carry, each tab's layout at the node cap.
    let tab = crate::TabView {
        id: crate::TabId(u64::MAX),
        title: widest_name(),
        layout: crate::LayoutView {
            nodes: crate::WireVec::try_new(vec![
                crate::LayoutNode::Leaf(crate::TerminalId(
                    u64::MAX
                ));
                MAX_LAYOUT_NODES
            ])
            .expect("within the node cap"),
        },
        focused: crate::TerminalId(u64::MAX),
        status: crate::StatusView::NeedsYou,
    };
    let workspace = ServerMsg::Workspace(crate::WorkspaceView {
        id: crate::WorkspaceId(u64::MAX),
        name: widest_name(),
        tabs: crate::WireVec::try_new(vec![tab; MAX_WORKSPACE_TERMINALS]).expect("within the cap"),
        active_tab: u32::MAX,
        scratch: Some(crate::ScratchView {
            term: crate::TerminalId(u64::MAX),
            shown: true,
        }),
        terminals: crate::WireVec::try_new(vec![widest_terminal_view(); MAX_WORKSPACE_TERMINALS])
            .expect("within the cap"),
        repo: Some(longest_path()),
    });
    let len = framed_len(&workspace);
    assert!(len <= MAX_FRAME, "the workspace view is {len} bytes");
}

#[test]
fn over_cap_server_fields_are_refused_while_decoding() {
    // A message's bytes are its variant index, then its fields: a tuple of plain values encodes as a message whose
    // fields would be over their caps.
    let index = |msg: &ServerMsg| postcard::to_allocvec(msg).expect("encodes")[0];
    let decode = |bytes: Vec<u8>| postcard::from_bytes::<ServerMsg>(&bytes);
    let notice = index(&ServerMsg::notice(""));
    let text = |n: usize| postcard::to_allocvec(&(notice, "n".repeat(n))).expect("encodes");
    assert!(decode(text(MAX_NOTICE)).is_ok());
    assert_eq!(
        decode(text(MAX_NOTICE + 1)),
        Err(postcard::Error::SerdeDeCustom)
    );
    let list = index(&ServerMsg::Workspaces(crate::WireVec::default()));
    let summaries = |n: usize| {
        postcard::to_allocvec(&(list, vec![crate::WorkspaceSummary::default(); n]))
            .expect("encodes")
    };
    assert!(decode(summaries(MAX_WORKSPACES)).is_ok());
    assert_eq!(
        decode(summaries(MAX_WORKSPACES + 1)),
        Err(postcard::Error::SerdeDeCustom)
    );
}

#[test]
fn over_cap_link_fields_are_refused_while_decoding() {
    // A `Link` is its variant index, the terminal, the request, then `Some` and a `LinkView`: its ranges, then its
    // target (the variant, then the string). Plain values encode it with fields over their caps.
    let index = postcard::to_allocvec(&ServerMsg::Link {
        term: term(),
        request: 1,
        link: None,
    })
    .expect("encodes")[0];
    let decode = |bytes: Vec<u8>| postcard::from_bytes::<ServerMsg>(&bytes);
    let link = |ranges: usize, url: usize| {
        let view = (
            vec![crate::PosRange::default(); ranges],
            (0u8, "u".repeat(url)),
        );
        postcard::to_allocvec(&(index, term(), 1u32, Some(view))).expect("encodes")
    };
    assert!(decode(link(MAX_LINK_RANGES, MAX_LINK_BYTES)).is_ok());
    assert_eq!(
        decode(link(MAX_LINK_RANGES + 1, 1)),
        Err(postcard::Error::SerdeDeCustom)
    );
    assert_eq!(
        decode(link(1, MAX_LINK_BYTES + 1)),
        Err(postcard::Error::SerdeDeCustom)
    );
}
