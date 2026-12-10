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

fn workspace_with_repo(n: usize) -> ServerMsg {
    use crate::{ContextView, TerminalView, WorkspaceView};
    ServerMsg::Workspace(WorkspaceView {
        terminals: vec![TerminalView {
            context: Some(ContextView {
                repo: "r".repeat(n),
                ..ContextView::default()
            }),
            ..TerminalView::default()
        }],
        ..WorkspaceView::default()
    })
}

#[test]
fn workspace_caps_enforced() {
    use crate::{AttachTo, TerminalView, WorkspaceId, WorkspaceSummary, WorkspaceView};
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
    let list = |n: usize| ServerMsg::Workspaces(vec![WorkspaceSummary::default(); n]);
    assert!(validate_server_msg(&list(MAX_WORKSPACES)).is_ok());
    assert!(validate_server_msg(&list(MAX_WORKSPACES + 1)).is_err());
    let long_name = WorkspaceSummary {
        name: "x".repeat(257),
        ..WorkspaceSummary::default()
    };
    assert!(validate_server_msg(&ServerMsg::Workspaces(vec![long_name])).is_err());
    assert!(validate_server_msg(&workspace_with_repo(4096)).is_ok());
    assert!(validate_server_msg(&workspace_with_repo(4097)).is_err());
    let many = ServerMsg::Workspace(WorkspaceView {
        terminals: vec![TerminalView::default(); MAX_LAYOUT_NODES + 1],
        ..WorkspaceView::default()
    });
    assert!(validate_server_msg(&many).is_err());
    let offer = ServerMsg::RepoOffer {
        term: crate::TerminalId(1),
        repo: "r".repeat(4097),
        repo_name: "r".into(),
    };
    assert!(validate_server_msg(&offer).is_err());
}

/// Asserts `build(limit)` passes and `build(limit + 1)` is rejected.
#[track_caller]
fn at_and_over(limit: usize, build: impl Fn(usize) -> ServerMsg) {
    assert!(validate_server_msg(&build(limit)).is_ok(), "at {limit}");
    assert!(
        validate_server_msg(&build(limit + 1)).is_err(),
        "over {limit}"
    );
}

#[test]
fn every_workspace_field_cap_is_enforced() {
    use crate::{
        BranchView, ContextView, TerminalView, WorkspaceId, WorkspaceSummary, WorkspaceView,
    };
    let in_ctx = |ctx: ContextView| {
        ServerMsg::Workspace(WorkspaceView {
            terminals: vec![TerminalView {
                context: Some(ctx),
                ..TerminalView::default()
            }],
            ..WorkspaceView::default()
        })
    };
    at_and_over(MAX_ARG, |n| {
        in_ctx(ContextView {
            worktree: Some("w".repeat(n)),
            ..ContextView::default()
        })
    });
    at_and_over(MAX_TITLE, |n| {
        in_ctx(ContextView {
            repo_name: "n".repeat(n),
            ..ContextView::default()
        })
    });
    at_and_over(MAX_TITLE, |n| {
        in_ctx(ContextView {
            branch: BranchView::Named("\u{e9}".repeat(n)),
            ..ContextView::default()
        })
    });
    at_and_over(MAX_TITLE, |n| {
        in_ctx(ContextView {
            branch: BranchView::Detached("d".repeat(n)),
            ..ContextView::default()
        })
    });
    at_and_over(MAX_ARG, |n| {
        ServerMsg::Workspace(WorkspaceView {
            repo: Some("r".repeat(n)),
            ..WorkspaceView::default()
        })
    });
    at_and_over(MAX_TITLE, |n| {
        ServerMsg::Workspace(WorkspaceView {
            name: "n".repeat(n),
            ..WorkspaceView::default()
        })
    });
    at_and_over(MAX_ARG, |n| {
        ServerMsg::Workspaces(vec![WorkspaceSummary {
            id: WorkspaceId(1),
            repo: Some("r".repeat(n)),
            ..WorkspaceSummary::default()
        }])
    });
    at_and_over(MAX_TITLE, |n| ServerMsg::RepoOffer {
        term: crate::TerminalId(1),
        repo: "r".into(),
        repo_name: "n".repeat(n),
    });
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
fn visible_matches_over_the_cap_are_refused() {
    let matches = |n| ServerMsg::SearchMatches {
        term: term(),
        request: 1,
        matches: vec![crate::PosRange::default(); n],
    };
    assert!(validate_server_msg(&matches(MAX_VISIBLE_MATCHES)).is_ok());
    assert!(validate_server_msg(&matches(MAX_VISIBLE_MATCHES + 1)).is_err());
}

fn link(ranges: usize, target: crate::LinkTargetView) -> ServerMsg {
    ServerMsg::Link {
        term: term(),
        request: 1,
        link: Some(crate::LinkView::new(
            vec![crate::PosRange::default(); ranges],
            target,
        )),
    }
}

#[test]
fn link_ranges_over_the_cap_are_refused() {
    let url = || crate::LinkTargetView::Url("https://a.example".into());
    assert!(validate_server_msg(&link(MAX_LINK_RANGES, url())).is_ok());
    assert!(validate_server_msg(&link(MAX_LINK_RANGES + 1, url())).is_err());
}

#[test]
fn link_strings_over_the_cap_are_refused() {
    use crate::LinkTargetView as T;
    let targets = |len: usize| {
        let s = "x".repeat(len);
        [
            T::Url(s.clone()),
            T::File {
                path: s.clone(),
                line: Some(1),
                col: None,
            },
            T::RefusedScheme(s.clone()),
            T::RefusedHost(s),
        ]
    };
    for target in targets(MAX_LINK_BYTES) {
        assert!(validate_server_msg(&link(1, target)).is_ok());
    }
    for target in targets(MAX_LINK_BYTES + 1) {
        assert!(
            validate_server_msg(&link(1, target.clone())).is_err(),
            "{target:?}"
        );
    }
}

#[test]
fn bad_pattern_message_over_the_cap_is_refused() {
    let result = |len| ServerMsg::SearchResult {
        term: term(),
        request: 1,
        outcome: crate::SearchOutcome::BadPattern("x".repeat(len)),
    };
    assert!(validate_server_msg(&result(MAX_SEARCH_ERROR)).is_ok());
    assert!(validate_server_msg(&result(MAX_SEARCH_ERROR + 1)).is_err());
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

    let mut tab = crate::TabView::default();
    tab.layout.nodes = vec![crate::LayoutNode::Leaf(crate::TerminalId(1)); MAX_LAYOUT_NODES + 1];
    let mut ws = crate::WorkspaceView::default();
    ws.tabs.push(tab);
    assert!(validate_server_msg(&ServerMsg::Workspace(ws)).is_err());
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
fn closed_session_command_is_capped() {
    let closed = |n| {
        let v = crate::SessionView {
            last_command: Some("c".repeat(n)),
            ..crate::SessionView::default()
        };
        validate_server_msg(&ServerMsg::ClosedSessions(vec![v]))
    };
    assert!(closed(MAX_COMMAND).is_ok());
    assert!(closed(MAX_COMMAND + 1).is_err());
}

#[test]
fn held_command_is_capped() {
    use crate::{TerminalView, WorkspaceView};
    let held = |n| {
        validate_server_msg(&ServerMsg::Workspace(WorkspaceView {
            terminals: vec![TerminalView {
                held_command: Some("c".repeat(n)),
                ..TerminalView::default()
            }],
            ..WorkspaceView::default()
        }))
    };
    assert!(held(MAX_COMMAND).is_ok());
    assert!(held(MAX_COMMAND + 1).is_err());
}

fn entry(command: String) -> crate::ActivityEntryView {
    crate::ActivityEntryView {
        command,
        ..Default::default()
    }
}

fn activity(entries: Vec<crate::ActivityEntryView>) -> ServerMsg {
    ServerMsg::Activity {
        term: term(),
        reset: false,
        entries,
    }
}

#[test]
fn activity_caps_enforced() {
    let n = |n| validate_server_msg(&activity(vec![entry("c".into()); n]));
    assert!(n(MAX_ACTIVITY_ENTRIES).is_ok());
    assert!(n(MAX_ACTIVITY_ENTRIES + 1).is_err());
    let cmd = |n| validate_server_msg(&activity(vec![entry("c".repeat(n))]));
    assert!(cmd(MAX_COMMAND).is_ok());
    assert!(cmd(MAX_COMMAND + 1).is_err());
    assert_eq!(MAX_COMMAND + 1, 16_385);
    let out = |n| {
        validate_server_msg(&ServerMsg::ActivityOutput {
            term: term(),
            entry: 1,
            text: "o".repeat(n),
            truncated: false,
        })
    };
    assert!(out(MAX_ACTIVITY_OUTPUT).is_ok());
    assert!(out(MAX_ACTIVITY_OUTPUT + 1).is_err());
}

#[test]
fn terminal_status_caps_enforced() {
    let view = |msg: String, adapter: String| {
        let t = crate::TerminalView {
            status_msg: Some(msg),
            agent: Some(crate::AgentView {
                adapter,
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut ws = crate::WorkspaceView::default();
        ws.terminals.push(t);
        validate_server_msg(&ServerMsg::Workspace(ws))
    };
    assert!(view("m".repeat(MAX_STATUS_MSG), "a".repeat(MAX_AGENT_ID)).is_ok());
    assert!(view("m".repeat(MAX_STATUS_MSG + 1), "a".into()).is_err());
    assert!(view("m".into(), "a".repeat(MAX_AGENT_ID + 1)).is_err());
}

#[test]
fn terminal_profile_is_capped() {
    let view = |profile: String| {
        let t = crate::TerminalView {
            profile: Some(profile),
            ..Default::default()
        };
        let mut ws = crate::WorkspaceView::default();
        ws.terminals.push(t);
        validate_server_msg(&ServerMsg::Workspace(ws))
    };
    assert!(view("p".repeat(MAX_TITLE)).is_ok());
    assert!(view("p".repeat(MAX_TITLE + 1)).is_err());
    assert!(view("p\0".into()).is_err());
}

#[test]
fn consent_caps_enforced() {
    let view = |n: usize, adapter: usize| {
        let c = crate::ConsentView {
            adapter: "a".repeat(adapter),
            addition: "x".repeat(n),
            ..Default::default()
        };
        validate_server_msg(&ServerMsg::ConsentRequest(c))
    };
    assert!(view(MAX_CONSENT_TEXT, MAX_AGENT_ID).is_ok());
    assert!(view(MAX_CONSENT_TEXT + 1, 1).is_err());
    assert!(view(1, MAX_AGENT_ID + 1).is_err());
    let c = crate::ConsentView {
        path: "p".repeat(MAX_CONSENT_TEXT + 1),
        ..Default::default()
    };
    assert!(validate_server_msg(&ServerMsg::ConsentRequest(c)).is_err());
}

#[test]
fn notification_caps_enforced() {
    let note = |title: usize, body: usize| {
        let n = crate::NotificationView {
            title: Some("é".repeat(title)),
            body: "é".repeat(body),
            ..Default::default()
        };
        validate_server_msg(&ServerMsg::TerminalNotification(n))
    };
    assert!(note(MAX_NOTIFY_TITLE, MAX_NOTIFY_BODY).is_ok());
    assert!(note(MAX_NOTIFY_TITLE + 1, 0).is_err());
    assert!(note(0, MAX_NOTIFY_BODY + 1).is_err());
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

#[test]
fn session_profile_is_capped() {
    let closed = |n| {
        let v = crate::SessionView {
            profile: Some("p".repeat(n)),
            ..Default::default()
        };
        validate_server_msg(&ServerMsg::ClosedSessions(vec![v]))
    };
    assert!(closed(MAX_TITLE).is_ok());
    assert!(closed(MAX_TITLE + 1).is_err());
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
    let raise = |t: String| ServerMsg::Raise {
        activation_token: Some(t),
    };
    assert!(validate_server_msg(&raise("a".repeat(MAX_ACTIVATION_TOKEN))).is_ok());
    assert!(validate_server_msg(&raise("a".repeat(MAX_ACTIVATION_TOKEN + 1))).is_err());
    assert!(validate_server_msg(&raise("a b".into())).is_err());
    assert!(validate_server_msg(&raise("a\n".into())).is_err());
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

fn overview_of(ws: crate::OverviewWorkspace) -> ServerMsg {
    ServerMsg::Overview(crate::OverviewView {
        workspaces: vec![ws],
        ..Default::default()
    })
}

fn overview_with(terminals: usize, edit: impl Fn(&mut crate::OverviewTerminal)) -> ServerMsg {
    let mut t = crate::OverviewTerminal::default();
    edit(&mut t);
    overview_of(crate::OverviewWorkspace {
        tabs: vec![crate::OverviewTab {
            terminals: vec![t; terminals],
            ..Default::default()
        }],
        ..Default::default()
    })
}

#[test]
fn overview_caps() {
    let same = |_: &mut crate::OverviewTerminal| {};
    assert!(validate_server_msg(&overview_with(MAX_OVERVIEW_TERMINALS, same)).is_ok());
    assert!(validate_server_msg(&overview_with(MAX_OVERVIEW_TERMINALS + 1, same)).is_err());
    let title = |n: usize| overview_with(1, move |t| t.title = "t".repeat(n));
    assert!(validate_server_msg(&title(MAX_TITLE)).is_ok());
    assert!(validate_server_msg(&title(MAX_TITLE + 1)).is_err());
    let cwd = |n: usize| overview_with(1, move |t| t.cwd = Some("c".repeat(n)));
    assert!(validate_server_msg(&cwd(MAX_ARG)).is_ok());
    assert!(validate_server_msg(&cwd(MAX_ARG + 1)).is_err());
    // The embedded terminal view reuses the Workspace caps.
    let msg = |n: usize| overview_with(1, move |t| t.view.status_msg = Some("m".repeat(n)));
    assert!(validate_server_msg(&msg(MAX_STATUS_MSG)).is_ok());
    assert!(validate_server_msg(&msg(MAX_STATUS_MSG + 1)).is_err());
    let agent = |n: usize| {
        overview_with(1, move |t| {
            t.view.agent = Some(crate::AgentView {
                adapter: "a".repeat(n),
                ..Default::default()
            });
        })
    };
    assert!(validate_server_msg(&agent(MAX_AGENT_ID)).is_ok());
    assert!(validate_server_msg(&agent(MAX_AGENT_ID + 1)).is_err());
    // The scratch terminal and the workspace name are checked too.
    let scratch = crate::OverviewTerminal {
        title: "t".repeat(MAX_TITLE + 1),
        ..Default::default()
    };
    assert!(
        validate_server_msg(&overview_of(crate::OverviewWorkspace {
            scratch_terminal: Some(scratch),
            ..Default::default()
        }))
        .is_err()
    );
    assert!(
        validate_server_msg(&overview_of(crate::OverviewWorkspace {
            name: "n".repeat(MAX_TITLE + 1),
            ..Default::default()
        }))
        .is_err()
    );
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
