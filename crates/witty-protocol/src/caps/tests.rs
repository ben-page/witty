use super::*;
use crate::{ClientEnv, ClientMsg, LaunchSpec, ServerMsg};

mod actions;
mod git;
mod links;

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
                name: Some(crate::WireName::try_new("w".repeat(256)).expect("at the cap")),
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
fn switch_workspace_launch_is_validated() {
    use crate::AttachTo;
    let spec = LaunchSpec {
        profile: crate::WireName::cut("p\0"),
        ..LaunchSpec::default()
    };
    let msg = ClientMsg::SwitchWorkspace {
        to: AttachTo::Default,
        launch: Some(spec),
    };
    assert_eq!(
        validate_client_msg(&msg),
        Err(CapError::BadText { field: "profile" })
    );
}

#[test]
fn validate_rejects_oversized() {
    let resize = ClientMsg::Resize {
        term: term(),
        cols: 2000,
        rows: 10,
        cell_px: None,
    };
    assert!(validate_client_msg(&resize).is_err());
}

fn key_msg(event: crate::KeyEvent) -> ClientMsg {
    ClientMsg::Key {
        term: term(),
        event,
    }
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
fn row_starts_must_match_rows_when_present() {
    let update = |starts: Option<usize>| {
        ServerMsg::TermUpdate(crate::TermUpdate {
            cols: 80,
            rows: 3,
            row_starts: starts.map(|n| vec![crate::Pos::default(); n]),
            ..crate::TermUpdate::default()
        })
    };
    assert!(validate_server_msg(&update(Some(3))).is_ok());
    assert_eq!(
        validate_server_msg(&update(Some(2))),
        Err(CapError::CountMismatch {
            field: "row starts",
            expected: 3,
            actual: 2
        })
    );
    assert!(validate_server_msg(&update(Some(4))).is_err());
    // Unchanged since the last set: the client keeps that one.
    assert_eq!(validate_server_msg(&update(None)), Ok(()));
}

#[test]
fn failed_rows_must_be_on_the_screen() {
    let update = |failed: Option<Vec<u16>>| {
        ServerMsg::TermUpdate(crate::TermUpdate {
            cols: 80,
            rows: 3,
            failed_rows: failed,
            ..crate::TermUpdate::default()
        })
    };
    for ok in [None, Some(vec![]), Some(vec![0, 1, 2])] {
        assert_eq!(validate_server_msg(&update(ok)), Ok(()));
    }
    assert!(validate_server_msg(&update(Some(vec![3]))).is_err());
    assert!(validate_server_msg(&update(Some(vec![0, 0, 1, 2]))).is_err());
}

#[test]
fn validate_server_rejects_bad_update() {
    use crate::{EncodedRow, TermUpdate};
    let mut u = TermUpdate {
        cols: 80,
        rows: 24,
        row_starts: Some(vec![crate::Pos::default(); 24]),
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
    u.row_starts = Some(Vec::new());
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
            cell_px: None,
        })
    };
    assert!(ok(1, 1).is_ok());
    assert!(ok(MAX_DIM, MAX_DIM).is_ok());
    assert!(ok(0, 10).is_err());
    assert!(ok(10, 0).is_err());
    assert!(ok(MAX_DIM + 1, 10).is_err());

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

/// `n` copies of `s` as capped texts.
fn texts<const MAX: usize>(s: &str, n: usize) -> Vec<crate::WireText<MAX>> {
    vec![crate::WireText::try_new(s).expect("within the cap"); n]
}

/// A launch with every list full and every text at its cap: the most bytes a `LaunchSpec` holds.
fn spec_at_limits() -> crate::LaunchSpec {
    let arg = || crate::WireText::try_new("a".repeat(MAX_ARG)).expect("at the cap");
    crate::LaunchSpec {
        profile: crate::WireName::try_new("🦀".repeat(MAX_TITLE)).expect("at the cap"),
        command: crate::WireVec::try_new(vec![arg(); MAX_ARGS]).expect("at the cap"),
        cwd: crate::LaunchCwd::Path(crate::WirePath::new("/".repeat(MAX_ARG)).expect("at the cap")),
        env: crate::WireVec::try_new(vec![(arg(), arg()); MAX_ENV]).expect("at the cap"),
        shell_integration: true,
        agent: Some(crate::WireText::try_new("a".repeat(MAX_AGENT_ID)).expect("at the cap")),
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
fn launch_content_rules_reject_hostile_specs() {
    let pair = |k: &str, v: &str| {
        crate::WireVec::try_new(vec![(
            crate::WireText::try_new(k).expect("short"),
            crate::WireText::try_new(v).expect("short"),
        )])
        .expect("one pair")
    };
    let hostile: Vec<(&str, Hurt)> = vec![
        (
            "NUL arg",
            Box::new(|s| s.command = crate::WireVec::try_new(texts("a\0b", 1)).expect("one")),
        ),
        (
            "env key with =",
            Box::new(move |s| s.env = pair("A=B", "v")),
        ),
        ("empty env key", Box::new(move |s| s.env = pair("", "v"))),
        ("NUL env value", Box::new(move |s| s.env = pair("K", "v\0"))),
        ("NUL env key", Box::new(move |s| s.env = pair("K\0", "v"))),
        (
            "NUL profile",
            Box::new(|s| s.profile = crate::WireName::cut("p\0")),
        ),
        (
            "NUL agent",
            Box::new(|s| s.agent = Some(crate::WireText::try_new("a\0").expect("short"))),
        ),
        (
            "NUL path",
            Box::new(|s| {
                s.cwd = crate::LaunchCwd::Path(crate::WirePath::new("/a\0").expect("short"));
            }),
        ),
    ];
    for (name, hurt) in &hostile {
        let mut spec = crate::LaunchSpec::default();
        hurt(&mut spec);
        assert!(
            matches!(
                validate_client_msg(&launch(spec.clone())),
                Err(CapError::BadText { .. })
            ),
            "Launch: {name}"
        );
        assert!(
            matches!(
                validate_client_msg(&attach(spec)),
                Err(CapError::BadText { .. })
            ),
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
            profile: Some(crate::WireName::cut(profile)),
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
fn a_consent_adapter_with_a_nul_is_refused() {
    let consent = |adapter: &str| {
        validate_client_msg(&ClientMsg::Consent {
            adapter: crate::WireText::try_new(adapter).expect("within the cap"),
            about: crate::ConsentAbout::Activity,
            choice: crate::ConsentChoice::Add,
        })
    };
    assert!(consent(&"a".repeat(MAX_AGENT_ID)).is_ok());
    assert_eq!(consent("a\0"), Err(CapError::BadText { field: "adapter" }));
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
        command: crate::WireVec::try_new(texts("a\0b", 1)).expect("one"),
        ..Default::default()
    };
    assert!(reopen(Some(bad)).is_err());
}

/// An `Attach` whose `env` holds `value` in each of its four variables, one at a time, with the
/// variable's name.
fn env_attaches(value: &str) -> Vec<(&'static str, ClientMsg)> {
    let value = crate::WireText::try_new(value).expect("within the cap");
    let with = |set: fn(&mut ClientEnv, crate::WireText<MAX_ARG>)| {
        let mut env = ClientEnv::default();
        set(&mut env, value.clone());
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
    assert!(!valid_client_env_value("a\0"));
    assert!(!valid_client_env_value(""));
    assert!(!valid_client_env_value(&"a".repeat(MAX_ARG + 1)));
    assert!(valid_client_env_value(&"a".repeat(MAX_ARG)));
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
    nul.tabs[0].terminals[0].view.profile = Some(crate::WireName::cut("p\0"));
    assert!(validate_server_msg(&overview_of(vec![nul])).is_err());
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
        title: widest_name(),
        context: Some(crate::ContextView {
            repo: longest_path(),
            repo_name: widest_name(),
            worktree: Some(longest_path()),
            branch: crate::BranchView::Named(widest_name()),
        }),
        status: crate::StatusView::NeedsYou,
        progress: Some(crate::ProgressView::Paused(Some(100))),
        status_msg: Some(text_at()),
        agent: Some(crate::AgentView {
            adapter: text_at(),
            icon: Some([[u8::MAX; 4]; 8]),
            name: widest_name(),
            title: Some(widest_name()),
            session_id: Some(text_at()),
            messages: crate::MessagesView {
                count: u32::MAX,
                state: crate::MessagesStateView::NeedsRestart {
                    command: text_at(),
                    other_tab: true,
                },
                asking: Some(widest_name()),
                question: u64::MAX,
            },
        }),
        profile: Some(widest_name()),
        held_command: Some(text_at()),
        cwd: Some(longest_path()),
        place: Some(crate::PlaceView {
            label: widest_name(),
            heading: widest_name(),
        }),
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

/// A full part of the feed of messages between agents, every text at its cap, takes a small share of the frame: the
/// server cuts the feed by count alone.
#[test]
fn a_full_part_of_the_message_feed_fits_the_frame() {
    let party = crate::PartyView {
        id: u64::MAX,
        name: widest_name(),
        agent: widest_name(),
        term: Some(crate::TerminalId(u64::MAX)),
    };
    let message = crate::AgentMessageView {
        id: u64::MAX,
        from: party.clone(),
        to: party,
        text: text_at(),
        at_unix_ms: u64::MAX,
        state: crate::DeliveryView::Failed(crate::UndeliveredView::NotWoken { why: widest_name() }),
    };
    let pair = crate::PairView {
        a: u64::MAX,
        b: u64::MAX,
        stopped: true,
        asking: Some(crate::TerminalId(u64::MAX)),
        without_user: Some(u32::MAX),
    };
    let kind = crate::KindView {
        adapter: text_at(),
        name: widest_name(),
        on: true,
        change: Some(crate::KindChangeView::TurningOff),
    };
    let len = framed_len(&ServerMsg::AgentMessages {
        reset: true,
        messages: crate::WireVec::try_new(vec![message; crate::MAX_MESSAGES_PART])
            .expect("at the cap"),
        dropped: crate::WireVec::try_new(vec![u64::MAX; crate::MAX_AGENT_MESSAGES])
            .expect("at the cap"),
        pairs: crate::WireVec::try_new(vec![pair; crate::MAX_AGENT_PAIRS]).expect("at the cap"),
        kinds: crate::WireVec::try_new(vec![kind; crate::MAX_AGENT_KINDS]).expect("at the cap"),
    });
    assert!(len < 1024 * 1024, "a part is {len} bytes");
}

#[test]
fn the_largest_server_views_fit_the_frame() {
    // The Overview at every cap at once: as many workspaces, tabs and terminals as it may carry, every text widest.
    let terminal = crate::OverviewTerminal {
        view: widest_terminal_view(),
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
        truncated: true,
        crash_protection_off: Some(crate::CrashProtectionOffView::NoKeeper),
    });
    let len = framed_len(&overview);
    assert!(len <= MAX_SERVER_FRAME, "the Overview is {len} bytes");

    // The workspace view at every cap: as many tabs and terminals as it may carry, the combined layout and layer lists at their caps.
    let tab = crate::TabView {
        layers: crate::WireVec::try_new(vec![
            (
                crate::TerminalId(u64::MAX),
                crate::PaneLayer::Float {
                    pinned: true,
                    order: u16::MAX
                }
            );
            MAX_WORKSPACE_TERMINALS
        ])
        .expect("within layer cap"),
        custom_title: true,
        id: crate::TabId(u64::MAX),
        title: widest_name(),
        content: crate::TabContentView::Terminals {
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
        },
        status: crate::StatusView::NeedsYou,
    };
    let mut extra_tab = tab.clone();
    extra_tab.layers = crate::WireVec::default();
    extra_tab.layout_mut().expect("terminal tab").nodes = crate::WireVec::default();
    let mut tabs = vec![extra_tab; MAX_WORKSPACE_TABS];
    tabs[0] = tab;
    let workspace = ServerMsg::Workspace(crate::WorkspaceView {
        id: crate::WorkspaceId(u64::MAX),
        name: widest_name(),
        tabs: crate::WireVec::try_new(tabs).expect("within the cap"),
        active_tab: u32::MAX,
        scratch: Some(crate::ScratchView {
            term: crate::TerminalId(u64::MAX),
            shown: true,
        }),
        terminals: crate::WireVec::try_new(vec![widest_terminal_view(); MAX_WORKSPACE_TERMINALS])
            .expect("within the cap"),
        repo: Some(longest_path()),
        resize_after_return: crate::WireVec::try_new(vec![
            crate::TerminalId(u64::MAX);
            MAX_WORKSPACE_TERMINALS
        ])
        .expect("within the cap"),
    });
    let len = framed_len(&workspace);
    assert!(len <= MAX_SERVER_FRAME, "the workspace view is {len} bytes");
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
    let workspace = index(&ServerMsg::Workspace(crate::WorkspaceView::default()));
    let returned = |n: usize| {
        let w = crate::WorkspaceView::default();
        postcard::to_allocvec(&(
            workspace,
            w.id,
            w.name,
            w.tabs,
            w.active_tab,
            w.scratch,
            w.terminals,
            w.repo,
            vec![crate::TerminalId(1); n],
        ))
        .expect("encodes")
    };
    assert!(decode(returned(MAX_WORKSPACE_TERMINALS)).is_ok());
    assert_eq!(
        decode(returned(MAX_WORKSPACE_TERMINALS + 1)),
        Err(postcard::Error::SerdeDeCustom)
    );
    let placed = |name: crate::WireName| ServerMsg::Placed {
        workspace: crate::WorkspaceId(1),
        name,
        what: crate::PlacedView::Moved,
        elsewhere: false,
    };
    let moved = index(&placed(crate::WireName::cut("w")));
    let named = |n: usize| {
        postcard::to_allocvec(&(moved, 1u64, "w".repeat(n), 0u8, false)).expect("encodes")
    };
    assert_eq!(
        decode(named(256)),
        Ok(placed(crate::WireName::cut("w".repeat(256))))
    );
    assert_eq!(decode(named(257)), Err(postcard::Error::SerdeDeCustom));
}

/// `msg` framed by its sender and read back under `limit`, as the peer reads it; its body's length.
fn client_framed_len(msg: &ClientMsg, limit: usize) -> usize {
    let mut frame = Vec::new();
    crate::write_client_msg(&mut frame, msg).expect("within the client frame cap");
    let got: ClientMsg = crate::FrameReader::with_limit(frame.as_slice(), limit)
        .read_msg()
        .expect("decodes within the limit")
        .expect("one frame");
    assert_eq!(validate_client_msg(&got), Ok(()));
    assert_eq!(&got, msg);
    frame.len() - 4
}

#[test]
fn the_largest_valid_message_fits_its_frame_cap() {
    // After the handshake: a paste at its cap, and a launch with every list and text at its cap.
    let paste = ClientMsg::Paste {
        term: crate::TerminalId(u64::MAX),
        text: crate::WireText::try_new("p".repeat(MAX_PASTE)).expect("at the cap"),
    };
    let len = client_framed_len(&paste, MAX_CLIENT_FRAME);
    assert!(
        len > MAX_HANDSHAKE_FRAME,
        "a paste needs more than a handshake frame"
    );
    client_framed_len(&launch(spec_at_limits()), MAX_CLIENT_FRAME);
    // The handshake: the largest `Attach` (a full launch, a full session environment, a handoff token at its cap)
    // fits a handshake frame, and so does `Hello`.
    let var = || Some(crate::WireText::try_new("e".repeat(MAX_ARG)).expect("at the cap"));
    let attach = ClientMsg::Attach {
        to: crate::AttachTo::Handoff {
            request: crate::HandoffRequest::NewWorkspace {
                cwd_from: Some(crate::TerminalId(u64::MAX)),
            },
            activation_token: Some(
                crate::WireToken::try_new("t".repeat(MAX_ACTIVATION_TOKEN)).expect("at the cap"),
            ),
        },
        launch: Some(spec_at_limits()),
        env: Box::new(ClientEnv {
            display: var(),
            wayland_display: var(),
            ssh_auth_sock: var(),
            session_bus: var(),
        }),
    };
    let len = client_framed_len(&attach, MAX_HANDSHAKE_FRAME);
    assert!(len > 3 * 1024 * 1024, "the Attach is {len} bytes");
    let hello = ClientMsg::Hello {
        proto: u32::MAX,
        client_version: crate::WireVersion::try_new("v".repeat(MAX_VERSION)).expect("at the cap"),
    };
    client_framed_len(&hello, MAX_HANDSHAKE_FRAME);
}

#[test]
fn an_activation_token_may_hold_non_ascii_text_within_the_byte_cap() {
    for good in [
        "h\u{f4}te-123_TIME4567",
        "\u{4e3b}\u{673a}-9_TIME1",
        "\u{1f980}host_TIME2",
        "kwin-535",
        "host_TIME1",
    ] {
        assert!(valid_activation_token(good), "{good:?}");
        assert!(crate::WireToken::try_new(good).is_ok(), "{good:?}");
    }
    // 128 two-byte chars are 256 bytes; one more byte is over, by bytes and not by chars.
    let at_cap = "\u{e9}".repeat(MAX_ACTIVATION_TOKEN / 2);
    assert_eq!(at_cap.len(), MAX_ACTIVATION_TOKEN);
    assert!(valid_activation_token(&at_cap));
    let over = format!("{at_cap}a");
    assert!(!valid_activation_token(&over));
    assert_eq!(
        crate::WireToken::try_new(over),
        Err(CapError::TooLarge {
            field: "activation token",
            limit: MAX_ACTIVATION_TOKEN,
            actual: MAX_ACTIVATION_TOKEN + 1,
        })
    );
    for bad in [
        " ",
        "a b",
        "a\tb",
        "a\nb",
        "a\0b",
        "\x7f",
        "\u{85}",
        "\u{a0}",
        "\u{2028}",
        "\u{202e}",
        "a\u{200b}",
    ] {
        assert!(!valid_activation_token(bad), "{bad:?}");
        assert!(crate::WireToken::try_new(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn an_empty_activation_token_is_refused() {
    // The one rule (#125, #549): 1 to 256 bytes of UTF-8, no whitespace, control or format character.
    assert!(!valid_activation_token(""));
    assert_eq!(
        crate::WireToken::try_new(""),
        Err(CapError::BadText {
            field: "activation token"
        })
    );
    assert!(valid_activation_token(
        &"~!".repeat(MAX_ACTIVATION_TOKEN / 2)
    ));
    assert!(crate::WireToken::try_new("a".repeat(MAX_ACTIVATION_TOKEN)).is_ok());
    for bad in ["a b", "a\nb", "\x7f"] {
        assert!(!valid_activation_token(bad), "{bad:?}");
        assert!(crate::WireToken::try_new(bad).is_err(), "{bad:?}");
    }
    assert_eq!(
        crate::WireToken::try_new("a".repeat(MAX_ACTIVATION_TOKEN + 1)),
        Err(CapError::TooLarge {
            field: "activation token",
            limit: MAX_ACTIVATION_TOKEN,
            actual: MAX_ACTIVATION_TOKEN + 1,
        })
    );
    // On the wire, in either direction, an empty token is refused while it decodes, as a cap refusal; no token is
    // `None`.
    let reveal = postcard::to_allocvec(&ClientMsg::Reveal {
        term: term(),
        activation_token: None,
    })
    .expect("encodes");
    let with_token = |token: &str| {
        let mut body = reveal[..reveal.len() - 1].to_vec();
        body.extend(postcard::to_allocvec(&Some(token)).expect("encodes"));
        body
    };
    let read = |body: Vec<u8>| {
        let mut frame = u32::try_from(body.len())
            .expect("small")
            .to_le_bytes()
            .to_vec();
        frame.extend(body);
        crate::FrameReader::new(frame.as_slice()).read_msg::<ClientMsg>()
    };
    assert!(matches!(
        read(with_token("tok-1")),
        Ok(Some(ClientMsg::Reveal { activation_token: Some(t), .. })) if t == "tok-1"
    ));
    let err = read(with_token("")).expect_err("refused");
    assert_eq!(
        crate::cap_refusal(&err),
        Some(&CapError::BadText {
            field: "activation token"
        })
    );
    assert!(err.to_string().starts_with("Reveal: "), "{err}");
    let raise = postcard::to_allocvec(&ServerMsg::Raise {
        activation_token: None,
    })
    .expect("encodes");
    let mut body = raise[..raise.len() - 1].to_vec();
    body.extend(postcard::to_allocvec(&Some("")).expect("encodes"));
    assert_eq!(
        postcard::from_bytes::<ServerMsg>(&body),
        Err(postcard::Error::SerdeDeCustom)
    );
}

#[test]
fn over_cap_client_fields_are_refused_while_decoding() {
    // A message's bytes are its variant index, then its fields: a tuple of plain values encodes as a message whose
    // field is over its cap. Each is read as the server reads it: refused, with the cap, the message named.
    let index = |msg: &ClientMsg| postcard::to_allocvec(msg).expect("encodes")[0];
    let refusal = |body: Vec<u8>| {
        let mut frame = u32::try_from(body.len())
            .expect("small")
            .to_le_bytes()
            .to_vec();
        frame.extend(body);
        let err = crate::FrameReader::new(frame.as_slice())
            .read_msg::<ClientMsg>()
            .expect_err("refused");
        let cap = crate::cap_refusal(&err).cloned().expect("a cap refusal");
        (err.to_string(), cap)
    };
    let too_large = |field, limit: usize, actual| CapError::TooLarge {
        field,
        limit,
        actual,
    };
    let paste = index(&ClientMsg::Paste {
        term: term(),
        text: crate::WireText::default(),
    });
    let body = postcard::to_allocvec(&(paste, 1u64, "p".repeat(MAX_PASTE + 1))).expect("encodes");
    let (said, cap) = refusal(body);
    assert_eq!(cap, too_large("text", MAX_PASTE, MAX_PASTE + 1));
    assert_eq!(
        said,
        format!(
            "Paste: text is {}, over the limit of {MAX_PASTE}",
            MAX_PASTE + 1
        )
    );
    let paste_raw = index(&ClientMsg::PasteRaw {
        term: term(),
        text: crate::WireText::default(),
    });
    let body =
        postcard::to_allocvec(&(paste_raw, 1u64, "p".repeat(MAX_PASTE + 1))).expect("encodes");
    let (said, cap) = refusal(body);
    assert_eq!(cap, too_large("text", MAX_PASTE, MAX_PASTE + 1));
    assert_eq!(
        said,
        format!(
            "PasteRaw: text is {}, over the limit of {MAX_PASTE}",
            MAX_PASTE + 1
        )
    );
    let rename = index(&ClientMsg::RenameWorkspace {
        workspace: crate::WorkspaceId(1),
        name: crate::WireName::default(),
    });
    let body = postcard::to_allocvec(&(rename, 1u64, "é".repeat(MAX_TITLE + 1))).expect("encodes");
    assert_eq!(refusal(body).1, too_large("name", MAX_TITLE, MAX_TITLE + 1));
    // A new workspace's name, by attach or by switch, has the same cap: AttachTo::NewWorkspace is variant 2, its
    // `cwd_from` an Option, then its `name` an Option.
    let new_named = |msg: u8| (msg, 2u8, None::<u64>, Some("é".repeat(MAX_TITLE + 1)));
    let switch = index(&ClientMsg::SwitchWorkspace {
        to: crate::AttachTo::Default,
        launch: None,
    });
    for msg in [index(&attach(LaunchSpec::default())), switch] {
        let body = postcard::to_allocvec(&new_named(msg)).expect("encodes");
        assert_eq!(refusal(body).1, too_large("name", MAX_TITLE, MAX_TITLE + 1));
    }
    let hello = index(&ClientMsg::Hello {
        proto: 1,
        client_version: "".into(),
    });
    let body = postcard::to_allocvec(&(hello, 1u32, "v".repeat(MAX_VERSION + 1))).expect("encodes");
    assert_eq!(
        refusal(body).1,
        too_large("text", MAX_VERSION, MAX_VERSION + 1)
    );
    // A close's tabs: more than a workspace holds (CloseTarget::Tabs is variant 1).
    let close = index(&ClientMsg::CloseUnlessRunning(
        crate::CloseTarget::Terminal(term()),
    ));
    let ids = vec![1u64; MAX_WORKSPACE_TABS + 1];
    let body = postcard::to_allocvec(&(close, 1u8, ids)).expect("encodes");
    let (said, cap) = refusal(body);
    assert_eq!(
        cap,
        too_large("list", MAX_WORKSPACE_TABS, MAX_WORKSPACE_TABS + 1)
    );
    assert!(said.starts_with("CloseUnlessRunning: list"), "{said}");
    // A launch's arguments: one too many (refused by the claim, before an argument is read), and one too long.
    let launch_index = index(&launch(LaunchSpec::default()));
    let body = postcard::to_allocvec(&(launch_index, "", vec![""; MAX_ARGS + 1])).expect("encodes");
    let (said, cap) = refusal(body);
    assert_eq!(cap, too_large("list", MAX_ARGS, MAX_ARGS + 1));
    assert!(said.starts_with("Launch: list"), "{said}");
    let body =
        postcard::to_allocvec(&(launch_index, "", vec!["a".repeat(MAX_ARG + 1)])).expect("encodes");
    assert_eq!(refusal(body).1, too_large("text", MAX_ARG, MAX_ARG + 1));
}

#[test]
fn resize_metrics_need_two_nonzero_dimensions() {
    let ok = |cell_px| {
        validate_client_msg(&ClientMsg::Resize {
            term: term(),
            cols: 80,
            rows: 24,
            cell_px,
        })
    };
    assert!(ok(None).is_ok());
    assert!(ok(Some((1, u16::MAX))).is_ok());
    assert!(ok(Some((0, 18))).is_err());
    assert!(ok(Some((9, 0))).is_err());
}

#[test]
fn workspace_pane_limits_apply_across_tabs() {
    let mut tab = crate::TabView {
        layers: crate::WireVec::try_new(vec![
            (
                crate::TerminalId(1),
                crate::PaneLayer::Float {
                    pinned: false,
                    order: 0
                }
            );
            MAX_WORKSPACE_TERMINALS
        ])
        .expect("one tab fits"),
        ..Default::default()
    };
    let doubled = |tab: crate::TabView| {
        ServerMsg::Workspace(crate::WorkspaceView {
            tabs: [tab.clone(), tab].into(),
            ..Default::default()
        })
    };
    assert!(matches!(
        validate_server_msg(&doubled(tab.clone())),
        Err(CapError::TooLarge {
            field: "workspace pane layers",
            ..
        })
    ));
    tab.layers = crate::WireVec::default();
    tab.content = crate::TabContentView::Terminals {
        layout: crate::LayoutView {
            nodes: crate::WireVec::try_new(vec![
                crate::LayoutNode::Leaf(crate::TerminalId(1));
                MAX_LAYOUT_NODES
            ])
            .expect("one tab fits"),
        },
        focused: crate::TerminalId(1),
    };
    assert!(matches!(
        validate_server_msg(&doubled(tab)),
        Err(CapError::TooLarge {
            field: "workspace layout nodes",
            ..
        })
    ));
}
