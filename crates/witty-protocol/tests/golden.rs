//! Golden bytes: the exact framed encoding of representative messages.
//!
//! These pin the wire format. If one fails, the encoding changed: a client and server of different builds can no
//! longer talk. ADR-0029's rule binds from 1.0: new variants only, at the end of their enum; nothing is appended to
//! an existing message or struct, no variant is reordered or removed, and bytes pinned here never change. Before
//! 1.0 (no v1.0 tag exists) a `PROTO_VERSION` bump may remove or append, and the pins move in that commit. Every
//! wire change bumps `PROTO_VERSION` (ADR "feedback-tuned push protocol", Wire evolution), gets a sample in
//! `tests/samples` and its index in the pin table there, and a test here pins its bytes.
#![allow(clippy::expect_used)]
// Tests fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]

use witty_protocol::{
    ActivityEntryView, AttachTo, AttentionView, BranchView, ClientEnv, ClientMsg, ClientPrefs,
    CloseTarget, Color, ConsentAbout, ConsentChoice, ConsentKindView, ConsentView, ContextView,
    CrashProtectionOffView, CursorShape, EncodedRow, EntryStateView, HandoffRequest, KeyCode,
    KeyEvent, KeyKind, KeyName, LaunchCwd, LaunchPlace, LaunchSpec, LinkTargetView, LinkView,
    NotificationView, NotifySourceView, OccasionView, OverviewTab, OverviewTerminal, OverviewView,
    OverviewWorkspace, PROTO_VERSION, PlaceView, PlacedView, Pos, PosRange, Run, ScratchView,
    ScreenView, SearchFrom, SearchOutcome, SearchQuery, ServerMsg, SpanKind, StatusView, Style,
    TabId, TabView, TermUpdate, TerminalId, TerminalView, UrgencyView, WindowModeView, WireChars,
    WireName, WirePath, WireText, WireToken, WireVec, WorkspaceId, WorkspaceSummary,
    WorkspaceTarget, WorkspaceView, flags, write_msg,
};

fn framed<T: serde::Serialize>(msg: &T) -> Vec<u8> {
    let mut out = Vec::new();
    write_msg(&mut out, msg).expect("encode");
    out
}

fn hex(b: &[u8]) -> String {
    b.iter()
        .map(|x| format!("{x:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[track_caller]
fn assert_bytes<T: serde::Serialize>(msg: &T, want: &str) {
    assert_eq!(hex(&framed(msg)), want, "wire encoding changed");
}

#[test]
fn proto_version_is_69() {
    assert_eq!(PROTO_VERSION, 69);
    assert_bytes(
        &ClientMsg::ArrangePane {
            tab: TabId(2),
            term: TerminalId(3),
            action: witty_protocol::PaneAction::StackWith(TerminalId(4)),
        },
        "05 00 00 00 49 02 03 00 04",
    );
    assert_bytes(
        &ClientMsg::OpenLayout {
            workspace: WorkspaceId(2),
            name: WireName::cut("A"),
            nodes: [witty_protocol::LayoutLaunch::Pane {
                layer: None,
                spec: Box::default(),
                activity: true,
            }]
            .into(),
        },
        "0e 00 00 00 48 02 01 41 01 00 00 00 00 00 00 00 00 01",
    );
    assert_bytes(
        &ServerMsg::LayoutPanels {
            workspace: WorkspaceId(2),
            choices: [(TerminalId(3), true)].into(),
        },
        "05 00 00 00 29 02 01 03 01",
    );
    assert_bytes(
        &ClientMsg::Broadcast {
            tab: TabId(2),
            focused: TerminalId(3),
            members: [
                (TerminalId(3), witty_protocol::BroadcastChoice::Selected),
                (TerminalId(4), witty_protocol::BroadcastChoice::Selected),
            ]
            .into(),
            input: witty_protocol::BroadcastInput::Text(witty_protocol::WireText::cut(
                "a".to_owned(),
            )),
        },
        "0b 00 00 00 47 02 03 02 03 02 04 02 01 01 61",
    );
    assert_bytes(
        &ClientMsg::SwapPanes {
            tab: TabId(2),
            first: TerminalId(3),
            second: TerminalId(4),
        },
        "04 00 00 00 46 02 03 04",
    );
    assert_bytes(
        &witty_protocol::AgentView {
            icon: Some([[1, 2, 3, 4]; 8]),
            ..Default::default()
        },
        "29 00 00 00 00 00 00 00 01 01 02 03 04 01 02 03 04 01 02 03 04 01 02 03 04 01 02 03 04 01 02 03 04 01 02 03 04 01 02 03 04 00 00 00 00",
    );
    assert_bytes(
        &ClientMsg::CreateWorkspaceIn {
            directory: WirePath::new("/a").expect("fits"),
            name: None,
            launch: None,
        },
        "06 00 00 00 41 02 2f 61 00 00",
    );
    assert_bytes(
        &ClientMsg::MoveWorkspace {
            workspace: WorkspaceId::from(7),
            new_window: true,
        },
        "03 00 00 00 42 07 01",
    );
    assert_bytes(
        &ClientMsg::Hosting {
            workspace: WorkspaceId(2),
            tab: TabId(3),
            request: 7,
            query: Box::new(witty_protocol::hosting::HostingQuery::Discover),
        },
        "05 00 00 00 45 02 03 07 00",
    );
    assert_bytes(
        &ServerMsg::HostingResult {
            workspace: WorkspaceId(2),
            tab: TabId(3),
            request: 7,
            answer: Box::new(witty_protocol::hosting::HostingAnswer::DeleteCancelled),
        },
        "05 00 00 00 28 02 03 07 06",
    );
}

#[test]
fn installed_messages_are_pinned() {
    assert_bytes(
        &ClientMsg::Attach {
            to: AttachTo::Profiles,
            launch: None,
            env: Box::default(),
        },
        "07 00 00 00 14 06 00 00 00 00 00",
    );
    assert_bytes(&ClientMsg::RescanInstalled, "01 00 00 00 44");
    assert_bytes(
        &ServerMsg::Installed {
            agents: [].into(),
            shells: [].into(),
        },
        "03 00 00 00 27 00 00",
    );
}

#[test]
fn attach_as_the_tray_is_pinned() {
    // Appended in PROTO_VERSION 32: AttachTo::Tray is variant 4 and carries `launch_token`, an Option<WireToken>.
    assert_bytes(
        &ClientMsg::Attach {
            to: AttachTo::Tray { launch_token: None },
            launch: None,
            env: Box::default(),
        },
        "08 00 00 00 14 04 00 00 00 00 00 00",
    );
    assert_bytes(
        &ClientMsg::Attach {
            to: AttachTo::Tray {
                launch_token: Some(witty_protocol::WireToken::try_new("ab").expect("a token")),
            },
            launch: None,
            env: Box::default(),
        },
        "0b 00 00 00 14 04 01 02 61 62 00 00 00 00 00",
    );
}

#[test]
fn an_empty_overview_is_pinned() {
    // Tag 0x11, no workspace (len 0), desktop three false bools, truncated false, crash_protection_off None (since
    // PROTO_VERSION 33, last): a body of 7 bytes.
    assert_bytes(
        &ServerMsg::Overview(OverviewView::default()),
        "07 00 00 00 11 00 00 00 00 00 00",
    );
}

#[test]
fn an_overview_with_crash_protection_off_is_pinned() {
    // PROTO_VERSION 33: Some (01), then the reason: KeeperLost is variant 0, NoKeeper 1.
    for (why, want) in [
        (
            CrashProtectionOffView::KeeperLost,
            "08 00 00 00 11 00 00 00 00 00 01 00",
        ),
        (
            CrashProtectionOffView::NoKeeper,
            "08 00 00 00 11 00 00 00 00 00 01 01",
        ),
    ] {
        let mut view = OverviewView::default();
        view.crash_protection_off = Some(why);
        assert_bytes(&ServerMsg::Overview(view), want);
    }
}

#[test]
fn witty_mode_messages_are_pinned() {
    // PROTO_VERSION 29 (EndOlderTerminal removed): SetWittyMode is ClientMsg variant 60 (0x3c); PROTO_VERSION 28: it
    // and ServerMsg variant 31 (0x1f) WittyMode each carry one bool.
    assert_bytes(&ClientMsg::SetWittyMode { on: false }, "02 00 00 00 3c 00");
    assert_bytes(&ServerMsg::WittyMode { on: true }, "02 00 00 00 1f 01");
}

/// The handshake's bytes never change shape (ADR-0029): a newer or older
/// peer must still read them. Literal bytes, written by hand: a 4-byte
/// little-endian length, the variant, the varint version (16 = 0x10), then
/// the length-prefixed "1.0.0" (31 2e 30 2e 30).
#[test]
fn handshake_messages_are_frozen() {
    let hello = ClientMsg::Hello {
        proto: 16,
        client_version: "1.0.0".into(),
    };
    let welcome = ServerMsg::Welcome {
        proto: 16,
        server_version: "1.0.0".into(),
    };
    let incompatible = ServerMsg::Incompatible {
        server_proto: 16,
        server_version: "1.0.0".into(),
    };
    assert_eq!(
        framed(&hello),
        [
            0x08, 0, 0, 0, 0x00, 0x10, 0x05, 0x31, 0x2e, 0x30, 0x2e, 0x30
        ]
    );
    assert_eq!(
        framed(&welcome),
        [
            0x08, 0, 0, 0, 0x00, 0x10, 0x05, 0x31, 0x2e, 0x30, 0x2e, 0x30
        ]
    );
    assert_eq!(
        framed(&incompatible),
        [
            0x08, 0, 0, 0, 0x01, 0x10, 0x05, 0x31, 0x2e, 0x30, 0x2e, 0x30
        ]
    );
}

#[test]
fn new_workspace_attach_is_pinned() {
    // AttachTo::NewWorkspace is AttachTo variant 2, its `cwd_from` an
    // Option, then (PROTO_VERSION 23) its `name` an Option.
    assert_bytes(
        &ClientMsg::Attach {
            to: AttachTo::NewWorkspace {
                cwd_from: Some(TerminalId::from(9)),
                name: None,
            },
            launch: None,
            env: Box::default(),
        },
        "0a 00 00 00 14 02 01 09 00 00 00 00 00 00",
    );
    assert_bytes(
        &ClientMsg::Attach {
            to: AttachTo::NewWorkspace {
                cwd_from: None,
                name: None,
            },
            launch: None,
            env: Box::default(),
        },
        "09 00 00 00 14 02 00 00 00 00 00 00 00",
    );
    assert_bytes(
        &ClientMsg::Attach {
            to: AttachTo::NewWorkspace {
                cwd_from: None,
                name: Some(witty_protocol::WireName::cut("ab")),
            },
            launch: None,
            env: Box::default(),
        },
        "0c 00 00 00 14 02 00 01 02 61 62 00 00 00 00 00",
    );
}

#[test]
fn client_messages_are_pinned() {
    assert_bytes(
        &ClientMsg::Hello {
            proto: PROTO_VERSION,
            client_version: "witty".into(),
        },
        "08 00 00 00 00 45 05 77 69 74 74 79",
    );
    // Appended in PROTO_VERSION 3: Attach is ClientMsg variant 20 (0x14),
    // ClaimDroppedTab variant 23 (0x17).
    assert_bytes(
        &ClientMsg::Attach {
            to: AttachTo::Workspace(WorkspaceId::from(7)),
            launch: None,
            env: Box::default(),
        },
        "08 00 00 00 14 01 07 00 00 00 00 00",
    );
    assert_bytes(
        &ClientMsg::ClaimDroppedTab {
            tab: TabId::from(5),
            index: Some(2),
        },
        "04 00 00 00 17 05 01 02",
    );
    assert_bytes(&ClientMsg::PromoteScratch, "01 00 00 00 19");
    assert_bytes(&empty_launch(), "08 00 00 00 1a 00 00 00 00 01 00 00");
    // Appended in PROTO_VERSION 7: SetPrefs is variant 27 (0x1b), SwitchWorkspace 28
    // (0x1c), MoveTerminalToWorkspace 31 (0x1f); WindowModeView::Switcher is 1,
    // WorkspaceTarget::Repo is 2.
    let mut prefs = ClientPrefs::default();
    prefs.window_mode = WindowModeView::Switcher;
    prefs.auto_workspace_per_repo = true;
    assert_bytes(&ClientMsg::SetPrefs(prefs), "03 00 00 00 1b 01 01");
    assert_bytes(
        &ClientMsg::SwitchWorkspace {
            to: AttachTo::Workspace(WorkspaceId::from(7)),
            launch: None,
        },
        "04 00 00 00 1c 01 07 00",
    );
    assert_bytes(
        &ClientMsg::MoveTerminalToWorkspace {
            term: TerminalId::from(5),
            to: WorkspaceTarget::Repo,
        },
        "03 00 00 00 1f 05 02",
    );
    // Appended in PROTO_VERSION 16, after PromotePane: EndWorkspace is variant 53 (0x35), with one
    // WorkspaceId field (a varint).
    assert_bytes(
        &ClientMsg::EndWorkspace {
            workspace: WorkspaceId::from(7),
        },
        "02 00 00 00 35 07",
    );
}

#[test]
fn agent_client_messages_are_pinned() {
    // Appended in PROTO_VERSION 8: MarkSeen is ClientMsg variant 32 (0x20),
    // Consent variant 34 (0x22).
    assert_bytes(
        &ClientMsg::MarkSeen {
            term: TerminalId::from(7),
        },
        "02 00 00 00 20 07",
    );
    // ActivityOutput is ClientMsg variant 33 (0x21); entry 300 is the
    // varint ac 02.
    assert_bytes(
        &ClientMsg::ActivityOutput {
            term: TerminalId::from(7),
            entry: 300,
        },
        "04 00 00 00 21 07 ac 02",
    );
    // The last variant: an insert before it (not an append) moves its index.
    assert_bytes(
        &ClientMsg::Consent {
            adapter: WireText::cut("a"),
            about: ConsentAbout::Messages { question: 300 },
            choice: ConsentChoice::Never,
        },
        "07 00 00 00 22 01 61 01 ac 02 02",
    );
}

/// An empty profile and command, the default folder, no env, shell integration
/// on, no agent.
fn empty_spec() -> LaunchSpec {
    let mut spec = LaunchSpec::default();
    spec.cwd = LaunchCwd::Default;
    spec.shell_integration = true;
    spec
}

fn empty_launch() -> ClientMsg {
    ClientMsg::Launch {
        spec: empty_spec(),
        place: LaunchPlace::NewTab,
    }
}

#[test]
fn launch_and_reopen_are_pinned() {
    // Appended in PROTO_VERSION 5: ReopenClosed (variant 18) gains `rerun`,
    // Launch is variant 26 (0x1a), Attach (variant 20) gains `launch`.
    assert_bytes(
        &ClientMsg::ReopenClosed {
            session: witty_protocol::SessionId::from(8),
            rerun: true,
            launch: None,
        },
        "04 00 00 00 10 08 01 00",
    );
    // Appended in PROTO_VERSION 8: ReopenClosed gains `launch`.
    assert_bytes(
        &ClientMsg::ReopenClosed {
            session: witty_protocol::SessionId::from(8),
            rerun: true,
            launch: Some(empty_spec()),
        },
        "0a 00 00 00 10 08 01 01 00 00 00 00 01 00",
    );
    assert_bytes(&empty_launch(), "08 00 00 00 1a 00 00 00 00 01 00 00");
    assert_bytes(
        &ClientMsg::Attach {
            to: AttachTo::Default,
            launch: Some(empty_spec()),
            env: Box::default(),
        },
        "0d 00 00 00 14 00 01 00 00 00 00 01 00 00 00 00 00",
    );
}

/// Source `Osc99` (variant 1), title "hi", body "ok", `Critical` (variant 2),
/// `Unfocused` (variant 1).
fn notification() -> NotificationView {
    let mut n = NotificationView::default();
    n.term = TerminalId::from(7);
    n.source = NotifySourceView::Osc99;
    n.title = Some(WireName::cut("hi"));
    n.body = WireChars::cut("ok");
    n.urgency = Some(UrgencyView::Critical);
    n.occasion = Some(OccasionView::Unfocused);
    n
}

/// Since `PROTO_VERSION` 26 a screen update's row starts are optional: `01` before their count, and unchanged ones
/// (`None`) are the one byte `00` (#468).
#[test]
fn optional_row_starts_are_pinned() {
    let mut u = TermUpdate::default();
    u.term = TerminalId::from(7);
    u.cols = 4;
    u.rows = 1;
    u.row_starts = Some(vec![Pos::new(ScreenView::Primary, 300, 0)]);
    assert_bytes(
        &ServerMsg::TermUpdate(u.clone()),
        "20 00 00 00 03 07 00 04 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 01 01 00 ac 02 00 00 00 00 00 00 00",
    );
    u.row_starts = None;
    assert_bytes(
        &ServerMsg::TermUpdate(u.clone()),
        "1b 00 00 00 03 07 00 04 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00",
    );
    // Since `PROTO_VERSION` 65 the update ends with the failed commands' rows, optional in the same way (#115).
    u.failed_rows = Some(vec![0]);
    assert_bytes(
        &ServerMsg::TermUpdate(u),
        "1d 00 00 00 03 07 00 04 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 01 01 00",
    );
}

/// A workspace summary with every field set.
fn workspace_summary() -> WorkspaceSummary {
    let mut sum = WorkspaceSummary::default();
    sum.id = WorkspaceId::from(7);
    sum.name = WireName::cut("witty");
    sum.shown = true;
    sum.repo = Some(WirePath::new("/r/.git").expect("fits"));
    sum.tabs = 2;
    sum.owner = Some(witty_protocol::WindowId::from(5));
    sum.has_git = true;
    sum.directory = WirePath::new("/r");
    sum.needs_you = 3;
    sum
}

#[test]
fn server_messages_are_pinned() {
    let mut style = Style::default();
    style.fg = Color::Indexed(1);
    style.bg = Color::Rgb(1, 2, 3);
    style.flags = flags::BOLD | flags::OVERLINE;
    let mut run = Run::default();
    run.style = style;
    run.text = "hi".into();
    let mut row = EncodedRow::default();
    row.index = 1;
    row.runs = vec![run];
    row.zerowidth = vec![(1, "\u{301}".into())];
    let mut u = TermUpdate::default();
    u.term = TerminalId::from(7);
    u.seq = 300;
    u.cols = 4;
    u.rows = 2;
    u.changed = vec![row];
    u.cursor.row = 1;
    u.cursor.col = 2;
    u.cursor.visible = true;
    u.cursor.shape = CursorShape::default();
    u.modes.bracketed_paste = true;
    u.viewport_offset = 0;
    u.history = 5;
    u.row_starts = Some(vec![
        Pos::new(ScreenView::Primary, 300, 0),
        Pos::new(ScreenView::Primary, 300, 80),
    ]);
    u.oldest = Pos::new(ScreenView::Primary, 12, 0);
    let mut unset = u.clone();
    assert_bytes(
        &ServerMsg::TermUpdate(u),
        "38 00 00 00 03 07 ac 02 04 02 01 01 01 01 01 02 01 02 03 00 81 10 02 68 69 01 01 02 cc 81 00 01 02 01 00 00 00 01 00 00 00 00 00 05 01 02 00 ac 02 00 00 ac 02 50 00 0c 00 00 00 00",
    );
    // Appended in PROTO_VERSION 6: `CursorShape::Unset` is variant 3, the
    // cursor's last byte (after row 1, col 2, visible).
    unset.cursor.shape = CursorShape::Unset;
    assert_bytes(
        &ServerMsg::TermUpdate(unset),
        "38 00 00 00 03 07 ac 02 04 02 01 01 01 01 01 02 01 02 03 00 81 10 02 68 69 01 01 02 cc 81 00 01 02 01 03 00 00 01 00 00 00 00 00 05 01 02 00 ac 02 00 00 ac 02 50 00 0c 00 00 00 00",
    );
    assert_bytes(&CursorShape::Unset, "01 00 00 00 03");
    assert_bytes(&ServerMsg::WindowClosed, "01 00 00 00 08");
    // NeedsYou is variant 23 (0x17), appended in PROTO_VERSION 11; its count is a varint.
    assert_bytes(&ServerMsg::NeedsYou { count: 3 }, "02 00 00 00 17 03");
    // Appended in PROTO_VERSION 3: OpenWindow is ServerMsg variant 9; the
    // workspace ends with `scratch: Some(ScratchView { term 9, shown })`.
    assert_bytes(
        &ServerMsg::OpenWindow {
            workspace: WorkspaceId::from(7),
        },
        "02 00 00 00 09 07",
    );
    let mut ws = WorkspaceView::default();
    ws.id = WorkspaceId::from(7);
    let mut scratch = ScratchView::default();
    scratch.term = TerminalId::from(9);
    scratch.shown = true;
    ws.scratch = Some(scratch);
    assert_bytes(
        &ServerMsg::Workspace(ws),
        "0b 00 00 00 02 07 00 00 00 01 09 01 00 00 00",
    );
    assert_bytes(
        &ServerMsg::TabDropOffered {
            tab: TabId::from(5),
        },
        "02 00 00 00 0a 05",
    );
    // Appended in PROTO_VERSION 7: Workspaces is variant 11 (0x0b), RepoOffer 12 (0x0c).
    assert_bytes(
        &ServerMsg::Workspaces([workspace_summary()].into()),
        "1c 00 00 00 0b 01 07 05 77 69 74 74 79 01 01 07 2f 72 2f 2e 67 69 74 02 01 05 01 01 02 2f 72 03",
    );
    // The workspace gains `terminals` and `repo` after `scratch`; a terminal is
    // `id`, then `context: Option<ContextView { repo, repo_name, worktree, branch }>`,
    // and `BranchView::Named` is variant 1. PROTO_VERSION 8 appends the terminal's
    // `status` (Idle), `status_msg` and `agent` (both None): `00 00 00`; PROTO_VERSION 19 appends
    // its `profile` (None): `00`; PROTO_VERSION 20 its `held_command` (None): `00`.
    // Versions 57 and 59 append cwd and progress, both None. Version 67 puts the title (empty: `00`) after the id.
    // Version 68 appends the place (None).
    let mut ctx = ContextView::default();
    ctx.repo = WirePath::new("/r/.git").expect("fits");
    ctx.repo_name = WireName::cut("r");
    ctx.branch = BranchView::Named(WireName::cut("main"));
    let mut term = TerminalView::default();
    term.id = TerminalId::from(9);
    term.context = Some(ctx);
    let mut ws = WorkspaceView::default();
    ws.id = WorkspaceId::from(7);
    ws.terminals = [term].into();
    // PROTO_VERSION 35 appends the terminals to size again after a return.
    ws.resize_after_return = [TerminalId::from(9)].into();
    assert_bytes(
        &ServerMsg::Workspace(ws),
        "26 00 00 00 02 07 00 00 00 00 01 09 00 01 07 2f 72 2f 2e 67 69 74 01 72 00 01 04 6d 61 69 6e 00 00 00 00 00 00 00 00 00 01 09",
    );
    assert_bytes(
        &ServerMsg::RepoOffer {
            term: TerminalId::from(5),
            repo: WirePath::new("/r/.git").expect("fits"),
            repo_name: WireName::cut("r"),
        },
        "0c 00 00 00 0c 05 07 2f 72 2f 2e 67 69 74 01 72",
    );
}

#[test]
fn agent_server_messages_are_pinned() {
    // Appended in PROTO_VERSION 8: TabView gains `status` (NeedsYou is
    // StatusView variant 6); the workspace ends with empty `terminals` and no
    // `repo`, then an empty list of returned terminals. Version 36 inserts a
    // tab content discriminant before the layout (zero for a terminal tab).
    let mut tab = TabView::default();
    tab.status = StatusView::NeedsYou;
    // Version 43 adds the custom title flag after the status.
    tab.custom_title = true;
    let mut ws = WorkspaceView::default();
    ws.id = WorkspaceId::from(7);
    ws.tabs = [tab].into();
    assert_bytes(
        &ServerMsg::Workspace(ws),
        "11 00 00 00 02 07 00 01 00 00 00 00 00 06 01 00 00 00 00 00 00",
    );
    // Activity is ServerMsg variant 13 (0x0d); Failed is EntryStateView
    // variant 2; 1000 is the varint e8 07.
    let mut entry = ActivityEntryView::default();
    entry.id = 3;
    entry.command = WireText::cut("ls");
    entry.state = EntryStateView::Failed { exit: Some(1) };
    entry.started_unix_ms = Some(1000);
    entry.duration_ms = Some(5);
    entry.output_bytes = 10;
    entry.output_truncated = true;
    let mut activity = ServerMsg::Activity {
        term: TerminalId::from(7),
        reset: false,
        entries: [entry].into(),
    };
    assert_bytes(
        &activity,
        "12 00 00 00 0d 07 00 01 03 02 6c 73 02 01 02 01 e8 07 01 05 0a 01",
    );
    activity = ServerMsg::TerminalNotification(notification());
    // The last variant (16, 0x10): an insert before it (not an append) moves its index.
    assert_bytes(
        &activity,
        "0e 00 00 00 10 07 01 01 02 68 69 02 6f 6b 01 02 01 01",
    );
}

#[test]
fn activity_output_and_consent_request_are_pinned() {
    // ActivityOutput is ServerMsg variant 14 (0x0e): term 7, entry 3, text
    // "ok" (length 2), truncated.
    assert_bytes(
        &ServerMsg::ActivityOutput {
            term: TerminalId::from(7),
            entry: 3,
            text: WireText::cut("ok"),
            truncated: true,
        },
        "07 00 00 00 0e 07 03 02 6f 6b 01",
    );
    // ConsentRequest is ServerMsg variant 15 (0x0f): five strings, each its
    // length then its bytes ("a", "A", "/p", "{}", "s"), the fourth followed by whether the file exists, then its kind: Messages
    // is 1, with question 3 and the command "c".
    let mut consent = ConsentView::default();
    consent.adapter = WireText::cut("a");
    consent.agent_name = WireName::cut("A");
    consent.path = WireText::cut("/p");
    consent.addition = WireText::cut("{}");
    consent.file_exists = true;
    consent.summary = WireText::cut("s");
    consent.kind = ConsentKindView::Messages {
        question: 3,
        command: WireText::cut("c"),
    };
    assert_bytes(
        &ServerMsg::ConsentRequest(consent),
        "12 00 00 00 0f 01 61 01 41 02 2f 70 02 7b 7d 01 01 73 01 03 01 63",
    );
    // ConsentWithdrawn is variant 46 (0x2e); Activity is 0.
    assert_bytes(
        &ServerMsg::ConsentWithdrawn {
            adapter: WireText::cut("a"),
            about: ConsentAbout::Activity,
        },
        "04 00 00 00 2e 01 61 00",
    );
}

#[test]
fn overview_messages_are_pinned() {
    // Appended in PROTO_VERSION 9: AttachTo::Overview is variant 3; Reveal is
    // ClientMsg variant 37 (0x25), its token an Option<String>.
    assert_bytes(
        &ClientMsg::Attach {
            to: AttachTo::Overview,
            launch: None,
            env: Box::default(),
        },
        "07 00 00 00 14 03 00 00 00 00 00",
    );
    assert_bytes(
        &ClientMsg::Reveal {
            term: TerminalId::from(7),
            activation_token: Some(WireToken::try_new("t").expect("a valid token")),
        },
        "05 00 00 00 25 07 01 01 74",
    );
    // Raise is ServerMsg variant 18 (0x12); Overview is 17 (0x11).
    assert_bytes(
        &ServerMsg::Raise {
            activation_token: None,
        },
        "02 00 00 00 12 00",
    );
    let mut view = TerminalView::default();
    view.id = TerminalId::from(5);
    view.title = WireName::cut("sh");
    view.status = StatusView::NeedsYou;
    let mut term = OverviewTerminal::default();
    term.view = view;
    term.attention = AttentionView::Muted;
    term.busy = true;
    let mut tab = OverviewTab::default();
    tab.id = TabId::from(3);
    tab.title = WireName::cut("t");
    tab.status = StatusView::NeedsYou;
    tab.terminals = [term].into();
    let mut ws = OverviewWorkspace::default();
    ws.id = WorkspaceId::from(7);
    ws.name = WireName::cut("w");
    ws.detached_at_unix = Some(1000);
    ws.tabs = [tab].into();
    let mut overview = OverviewView::default();
    overview.workspaces = [ws].into();
    // workspaces: len 1; workspace: id 7, name "w", window None, detached
    // Some(1000 = e8 07), active_tab 0, tabs len 1; tab: id 3, title "t",
    // status 6, terminals len 1; terminal: view (id 5, title "sh" (in the view since PROTO_VERSION 65), context None, status 6,
    // no message, no agent, no profile, no held command, cwd, progress or place), attention 1 (Muted),
    // looking false, busy true; scratch None; desktop: three false bools; truncated (since PROTO_VERSION 24);
    // crash_protection_off None (since PROTO_VERSION 33, last).
    assert_bytes(
        &ServerMsg::Overview(overview.clone()),
        "26 00 00 00 11 01 07 01 77 00 01 e8 07 00 01 03 01 74 06 01 05 02 73 68 00 06 00 00 00 00 00 00 00 01 00 01 00 00 00 00 00 00",
    );
    overview.truncated = true;
    assert_bytes(
        &ServerMsg::Overview(overview),
        "26 00 00 00 11 01 07 01 77 00 01 e8 07 00 01 03 01 74 06 01 05 02 73 68 00 06 00 00 00 00 00 00 00 01 00 01 00 00 00 00 01 00",
    );
}

fn at(line: u64, offset: u32) -> Pos {
    Pos::new(ScreenView::Primary, line, offset)
}

#[test]
fn key_and_text_messages_are_pinned() {
    // Appended in PROTO_VERSION 10, after the Overview's seven: Key is ClientMsg variant 42 (0x2a),
    // Text 46, FocusReport 47. A `Char` key is `KeyCode` variant 0 then the char as a
    // length-prefixed string; `Named` is variant 1, and `KeyName::F` is variant 76 (0x4c).
    let mut event = KeyEvent::new(KeyCode::Char('a'), KeyKind::Press);
    event.mods = 5;
    event.text = WireText::cut("a");
    event.shifted = Some('A');
    event.base_layout = Some('a');
    assert_bytes(
        &ClientMsg::Key {
            term: TerminalId::from(7),
            event,
        },
        "0f 00 00 00 2a 07 00 01 61 05 00 01 61 01 01 41 01 01 61",
    );
    assert_bytes(
        &ClientMsg::Key {
            term: TerminalId::from(7),
            event: KeyEvent::new(KeyCode::Named(KeyName::F(12)), KeyKind::Release),
        },
        "0a 00 00 00 2a 07 01 4c 0c 00 02 00 00 00",
    );
    assert_bytes(
        &ClientMsg::Text {
            term: TerminalId::from(7),
            text: WireText::cut("日本"),
        },
        "09 00 00 00 2b 07 06 e6 97 a5 e6 9c ac",
    );
    assert_bytes(
        &ClientMsg::FocusReport {
            term: TerminalId::from(7),
            focused: true,
        },
        "03 00 00 00 2c 07 01",
    );
}

#[test]
fn a_search_from_the_edge_is_pinned() {
    // PROTO_VERSION 30: `SearchFrom::Edge` (1) and the screen (alternate is 1), where `At` (0) puts a position.
    let mut query = SearchQuery::new(WireText::cut("ab"), at(300, 5));
    query.from = SearchFrom::Edge(ScreenView::Alternate);
    assert_bytes(
        &ClientMsg::Search {
            term: TerminalId::from(7),
            request: 4,
            query,
        },
        "0b 00 00 00 2f 07 04 02 61 62 00 02 01 01 01",
    );
}

#[test]
fn query_messages_are_pinned() {
    let term = TerminalId::from(7);
    let range = PosRange::new(at(300, 5), at(300, 9));
    // ClientMsg variants 45 (0x2d) to 47. A `Pos` is screen (0 primary), line varint, offset varint.
    assert_bytes(
        &ClientMsg::SelectRange {
            term,
            range: PosRange::new(at(300, 5), Pos::new(ScreenView::Alternate, 2, 0)),
            block: true,
        },
        "0a 00 00 00 2d 07 00 ac 02 05 01 02 00 01",
    );
    assert_bytes(
        &ClientMsg::Span {
            term,
            request: 3,
            at: at(300, 5),
            kind: SpanKind::Line,
            word_chars: WireText::cut("-_"),
        },
        "0b 00 00 00 2e 07 03 00 ac 02 05 01 02 2d 5f",
    );
    // The query is pattern, kind (literal), case (smart is 2), from, direction (backward is 1). `from` is a
    // `SearchFrom`: `At` (0) and a position, or `Edge` (1) and a screen.
    assert_bytes(
        &ClientMsg::Search {
            term,
            request: 4,
            query: SearchQuery::new(WireText::cut("ab"), at(300, 5)),
        },
        "0e 00 00 00 2f 07 04 02 61 62 00 02 00 00 ac 02 05 01",
    );
    // ServerMsg variants 21 (0x15) and 22, after the Overview's four.
    assert_bytes(
        &ServerMsg::Span {
            term,
            request: 3,
            range: Some(range),
        },
        "0c 00 00 00 15 07 03 01 00 ac 02 05 00 ac 02 09",
    );
    assert_bytes(
        &ServerMsg::Span {
            term,
            request: 3,
            range: None,
        },
        "04 00 00 00 15 07 03 00",
    );
    let result = |outcome| ServerMsg::SearchResult {
        term,
        request: 4,
        outcome,
    };
    assert_bytes(
        &result(SearchOutcome::Found(range)),
        "0c 00 00 00 16 07 04 00 00 ac 02 05 00 ac 02 09",
    );
    assert_bytes(&result(SearchOutcome::NotFound), "04 00 00 00 16 07 04 01");
    assert_bytes(&result(SearchOutcome::Gone), "04 00 00 00 16 07 04 02");
    assert_bytes(
        &result(SearchOutcome::BadPattern(WireText::cut("x"))),
        "06 00 00 00 16 07 04 03 01 78",
    );
    // Appended in PROTO_VERSION 12: SearchVisible is ClientMsg variant 48 (0x30) and ScrollTo 49 (0x31);
    // SearchMatches is ServerMsg variant 24 (0x18).
    assert_bytes(
        &ClientMsg::SearchVisible {
            term,
            request: 5,
            query: SearchQuery::new(WireText::cut("ab"), at(300, 5)),
            within: range,
        },
        "16 00 00 00 30 07 05 02 61 62 00 02 00 00 ac 02 05 01 00 ac 02 05 00 ac 02 09",
    );
    assert_bytes(
        &ClientMsg::ScrollTo {
            term,
            at: at(300, 5),
        },
        "06 00 00 00 31 07 00 ac 02 05",
    );
    assert_bytes(
        &ServerMsg::SearchMatches {
            term,
            request: 5,
            matches: [range].into(),
        },
        "0c 00 00 00 18 07 05 01 00 ac 02 05 00 ac 02 09",
    );
    assert_bytes(
        &ServerMsg::SearchMatches {
            term,
            request: 5,
            matches: WireVec::default(),
        },
        "04 00 00 00 18 07 05 00",
    );
    // Appended in PROTO_VERSION 13: ScrollToOffset is ClientMsg variant 50 (0x32); the offset is a varint.
    assert_bytes(
        &ClientMsg::ScrollToOffset { term, offset: 300 },
        "04 00 00 00 32 07 ac 02",
    );
    assert_bytes(
        &ClientMsg::ScrollToOffset { term, offset: 0 },
        "03 00 00 00 32 07 00",
    );
}

#[test]
fn clear_all_is_pinned() {
    // Appended in PROTO_VERSION 14, after ScrollToOffset: MarkAllSeen is ClientMsg variant 51 (0x33),
    // a unit variant with no fields.
    assert_bytes(&ClientMsg::MarkAllSeen, "01 00 00 00 33");
}

#[test]
fn promote_pane_is_pinned() {
    // Appended in PROTO_VERSION 15, after MarkAllSeen: PromotePane is ClientMsg variant 52 (0x34),
    // with one TerminalId field (a varint).
    assert_bytes(
        &ClientMsg::PromotePane {
            term: TerminalId::from(3),
        },
        "02 00 00 00 34 03",
    );
}

#[test]
fn single_window_mode_is_pinned() {
    // Appended in PROTO_VERSION 17, after Switcher: WindowModeView::Single is 2. SetPrefs is ClientMsg variant
    // 27 (0x1b); auto workspace per repo off is 0.
    let mut prefs = ClientPrefs::default();
    prefs.window_mode = WindowModeView::Single;
    assert_bytes(&ClientMsg::SetPrefs(prefs), "03 00 00 00 1b 02 00");
}

#[test]
fn attach_env_is_pinned() {
    // Appended in PROTO_VERSION 18: `Attach.env` is a `ClientEnv` of four Option<String>s, in the order
    // display, wayland_display, ssh_auth_sock, session_bus.
    let mut env = ClientEnv::default();
    env.display = Some(WireText::cut(":0"));
    env.wayland_display = Some(WireText::cut("w"));
    env.session_bus = Some(WireText::cut("b"));
    assert_bytes(
        &ClientMsg::Attach {
            to: AttachTo::Default,
            launch: None,
            env: Box::new(env),
        },
        "0e 00 00 00 14 00 00 01 02 3a 30 01 01 77 00 01 01 62",
    );
}

#[test]
fn launch_handoff_is_pinned() {
    // Appended in PROTO_VERSION 17, after Tray: AttachTo::Handoff is variant 5, its request then an
    // Option<String> token. Attach is ClientMsg variant 20 (0x14); launch None is 0. HandoffRequest:
    // Raise 0, NewWorkspace 1 (an Option<TerminalId>), Workspace 2 (a varint id).
    let attach = |request| ClientMsg::Attach {
        to: AttachTo::Handoff {
            request,
            activation_token: Some(WireToken::try_new("t").expect("a valid token")),
        },
        launch: None,
        env: Box::default(),
    };
    assert_bytes(
        &attach(HandoffRequest::Raise),
        "0b 00 00 00 14 05 00 01 01 74 00 00 00 00 00",
    );
    assert_bytes(
        &attach(HandoffRequest::NewWorkspace {
            cwd_from: Some(TerminalId::from(9)),
        }),
        "0d 00 00 00 14 05 01 01 09 01 01 74 00 00 00 00 00",
    );
    assert_bytes(
        &ClientMsg::Attach {
            to: AttachTo::Handoff {
                request: HandoffRequest::Workspace(WorkspaceId::from(7)),
                activation_token: None,
            },
            launch: None,
            env: Box::default(),
        },
        "0a 00 00 00 14 05 02 07 00 00 00 00 00 00",
    );
    // After SearchMatches: HandedOff is ServerMsg variant 25 (0x19), with no fields.
    assert_bytes(&ServerMsg::HandedOff, "01 00 00 00 19");
}

#[test]
fn move_terminal_to_new_window_is_pinned() {
    // Appended in PROTO_VERSION 21, after AnswerHeld: MoveTerminalToNewWindow is ClientMsg variant 56
    // (0x38), with one TerminalId field (a varint).
    assert_bytes(
        &ClientMsg::MoveTerminalToNewWindow {
            term: TerminalId::from(5),
        },
        "02 00 00 00 38 05",
    );
}

#[test]
fn raise_workspace_is_pinned() {
    // Appended in PROTO_VERSION 17, after EndWorkspace: RaiseWorkspace is ClientMsg variant 54
    // (0x36), a WorkspaceId (a varint) then an Option<String> token.
    assert_bytes(
        &ClientMsg::RaiseWorkspace {
            workspace: WorkspaceId::from(7),
            activation_token: Some(WireToken::try_new("tok").expect("a valid token")),
        },
        "07 00 00 00 36 07 01 03 74 6f 6b",
    );
    assert_bytes(
        &ClientMsg::RaiseWorkspace {
            workspace: WorkspaceId::from(7),
            activation_token: None,
        },
        "03 00 00 00 36 07 00",
    );
}

#[test]
fn held_commands_are_pinned() {
    // Appended in PROTO_VERSION 20, after RaiseWorkspace: AnswerHeld is ClientMsg variant 55 (0x37), a
    // TerminalId (a varint) then a bool.
    assert_bytes(
        &ClientMsg::AnswerHeld {
            term: TerminalId::from(3),
            run: true,
        },
        "03 00 00 00 37 03 01",
    );
    // TerminalView's `held_command` follows `profile`: Some is 01, then the length-prefixed string.
    let mut term = TerminalView::default();
    term.id = TerminalId::from(9);
    term.held_command = Some(WireText::cut("make"));
    // No cwd, followed by progress (Some, Running, Some, 50).
    term.progress = Some(witty_protocol::ProgressView::Running(Some(50)));
    let mut ws = WorkspaceView::default();
    ws.id = WorkspaceId::from(7);
    ws.terminals = [term].into();
    assert_bytes(
        &ServerMsg::Workspace(ws),
        "1c 00 00 00 02 07 00 00 00 00 01 09 00 00 00 00 00 00 01 04 6d 61 6b 65 00 01 00 01 32 00 00 00",
    );
}

/// Appended in `PROTO_VERSION` 68, last in `TerminalView`: Some is 01, then the label and the heading.
#[test]
fn a_terminals_place_is_pinned() {
    let mut term = TerminalView::default();
    term.id = TerminalId::from(9);
    term.place = Some(PlaceView {
        label: WireName::cut("db"),
        heading: WireName::cut("db (psql)"),
    });
    let mut ws = WorkspaceView::default();
    ws.id = WorkspaceId::from(7);
    ws.terminals = [term].into();
    assert_bytes(
        &ServerMsg::Workspace(ws),
        "21 00 00 00 02 07 00 00 00 00 01 09 00 00 00 00 00 00 00 00 00 01 02 64 62 09 64 62 20 28 70 73 71 6c 29 00 00",
    );
}

#[test]
fn link_messages_are_pinned() {
    let term = TerminalId::from(7);
    let range = PosRange::new(at(300, 5), at(300, 9));
    // Appended in PROTO_VERSION 22, after MoveTerminalToNewWindow: LinkAt is ClientMsg variant 57 (0x39) since 24
    // removed three before it (26's removal lies after it): term, request, then a `Pos`.
    assert_bytes(
        &ClientMsg::LinkAt {
            term,
            request: 3,
            at: at(300, 5),
        },
        "07 00 00 00 39 07 03 00 ac 02 05",
    );
    // After HandedOff: Link is ServerMsg variant 26 (0x1a): term, request, then an Option<LinkView>; a
    // LinkView is its ranges (a length, then each range) and its target (the variant, then its fields).
    let link = |ranges: Vec<PosRange>, target| ServerMsg::Link {
        term,
        request: 3,
        link: Some(LinkView::new(ranges, target)),
    };
    assert_bytes(
        &link(
            vec![range],
            LinkTargetView::Url(witty_protocol::WireText::cut("ab")),
        ),
        "11 00 00 00 1a 07 03 01 01 00 ac 02 05 00 ac 02 09 00 02 61 62",
    );
    assert_bytes(
        &link(
            vec![],
            LinkTargetView::File {
                path: witty_protocol::WireText::cut("/p"),
                line: Some(3),
                col: None,
            },
        ),
        "0c 00 00 00 1a 07 03 01 00 01 02 2f 70 01 03 00",
    );
    assert_bytes(
        &link(
            vec![],
            LinkTargetView::RefusedScheme(witty_protocol::WireText::cut("x")),
        ),
        "08 00 00 00 1a 07 03 01 00 02 01 78",
    );
    assert_bytes(
        &link(
            vec![],
            LinkTargetView::RefusedHost(witty_protocol::WireText::cut("h")),
        ),
        "08 00 00 00 1a 07 03 01 00 03 01 68",
    );
    assert_bytes(
        &ServerMsg::Link {
            term,
            request: 3,
            link: None,
        },
        "04 00 00 00 1a 07 03 00",
    );
}

#[test]
fn tab_by_id_commands_are_pinned() {
    // PROTO_VERSION 24: SelectTab is ClientMsg variant 13 (0x0d), MoveTab 14 (0x0e); each names the tab by
    // TabId (a varint), MoveTab then the position `to`.
    assert_bytes(
        &ClientMsg::SelectTab {
            tab: TabId::from(5),
        },
        "02 00 00 00 0d 05",
    );
    assert_bytes(
        &ClientMsg::MoveTab {
            tab: TabId::from(5),
            to: 3,
        },
        "03 00 00 00 0e 05 03",
    );
}

#[test]
fn sync_and_synced_are_pinned() {
    // PROTO_VERSION 24, after LinkAt: Sync is ClientMsg variant 58 (0x3a); after Link: Synced is ServerMsg variant
    // 27 (0x1b). Each carries its id, a u64 varint.
    assert_bytes(&ClientMsg::Sync { id: 5 }, "02 00 00 00 3a 05");
    assert_bytes(&ClientMsg::Sync { id: 300 }, "03 00 00 00 3a ac 02");
    assert_bytes(&ServerMsg::Synced { id: 5 }, "02 00 00 00 1b 05");
    assert_bytes(&ServerMsg::Synced { id: 300 }, "03 00 00 00 1b ac 02");
}

#[test]
fn paste_raw_is_pinned() {
    // PROTO_VERSION 25, after Sync: PasteRaw is ClientMsg variant 59 (0x3b). Like Paste it carries the terminal id
    // (a u64 varint) and the text (a length-prefixed string).
    assert_bytes(
        &ClientMsg::PasteRaw {
            term: TerminalId(1),
            text: WireText::cut("a\u{1}b"),
        },
        "06 00 00 00 3b 01 03 61 01 62",
    );
}

#[test]
fn upgrade_messages_are_pinned() {
    // PROTO_VERSION 27, after Synced: Upgrading is ServerMsg variant 28 (0x1c), Relaunch 29 (0x1d) and UpgradeAborted
    // 30 (0x1e). Relaunch carries the program (a length-prefixed string) and the argument list (a length, then each
    // length-prefixed string); UpgradeAborted its text.
    assert_bytes(&ServerMsg::Upgrading, "01 00 00 00 1c");
    assert_bytes(
        &ServerMsg::Relaunch {
            exe: WirePath::new("/j").expect("short"),
            args: [WireText::cut("--overview")].into(),
        },
        "10 00 00 00 1d 02 2f 6a 01 0a 2d 2d 6f 76 65 72 76 69 65 77",
    );
    assert_bytes(
        &ServerMsg::UpgradeAborted {
            text: WireText::cut("no"),
        },
        "04 00 00 00 1e 02 6e 6f",
    );
}

#[test]
fn exiting_is_pinned() {
    // PROTO_VERSION 31, after WittyMode: Exiting is ServerMsg variant 32 (0x20), with no fields.
    assert_bytes(&ServerMsg::Exiting, "01 00 00 00 20");
    assert_eq!(
        witty_protocol::validate_server_msg(&ServerMsg::Exiting),
        Ok(())
    );
}

#[test]
fn close_unless_running_and_its_answer_are_pinned() {
    // PROTO_VERSION 34. After SetWittyMode: CloseUnlessRunning is ClientMsg variant 61 (0x3d), then its CloseTarget:
    // Terminal is 0 with an id, Tabs 1 with a list of ids.
    assert_bytes(
        &ClientMsg::CloseUnlessRunning(CloseTarget::Terminal(TerminalId::from(7))),
        "03 00 00 00 3d 00 07",
    );
    let tabs = CloseTarget::Tabs([TabId::from(5), TabId::from(300)].into());
    assert_bytes(
        &ClientMsg::CloseUnlessRunning(tabs.clone()),
        "06 00 00 00 3d 01 02 05 ac 02",
    );
    // After Exiting: CloseAsks is ServerMsg variant 33 (0x21): the target, `own`, `scratch`.
    assert_bytes(
        &ServerMsg::CloseAsks {
            target: tabs,
            own: true,
            scratch: false,
        },
        "08 00 00 00 21 01 02 05 ac 02 01 00",
    );
}

#[test]
fn placed_is_pinned() {
    // PROTO_VERSION 34, after CloseAsks: Placed is ServerMsg variant 34 (0x22): the workspace, its name, PlacedView
    // (Moved is 0, Opened 1), `elsewhere`.
    let placed = |what, elsewhere| ServerMsg::Placed {
        workspace: WorkspaceId::from(300),
        name: WireName::cut("ab"),
        what,
        elsewhere,
    };
    assert_bytes(
        &placed(PlacedView::Moved, true),
        "08 00 00 00 22 ac 02 02 61 62 00 01",
    );
    assert_bytes(
        &placed(PlacedView::Opened, false),
        "08 00 00 00 22 ac 02 02 61 62 01 00",
    );
}

#[test]
fn git_tabs_and_requests_have_distinct_encodings() {
    use witty_protocol::{GitOpen, GitPageView, TabContentView};
    assert_bytes(
        &ClientMsg::OpenGit {
            workspace: WorkspaceId::from(1),
            target: GitOpen::Terminal(TerminalId::from(9)),
            another: false,
        },
        "05 00 00 00 3e 01 00 09 00",
    );
    assert_bytes(
        &ClientMsg::OpenGit {
            workspace: WorkspaceId(1),
            target: GitOpen::Worktree {
                tab: TabId(4),
                path: WirePath::new("/r").expect("fits"),
            },
            another: false,
        },
        "08 00 00 00 3e 01 03 04 02 2f 72 00",
    );
    assert_bytes(
        &ClientMsg::GitPage {
            tab: TabId::from(4),
            page: GitPageView::History,
        },
        "03 00 00 00 3f 04 02",
    );
    assert_bytes(
        &ClientMsg::OpenGit {
            workspace: WorkspaceId(1),
            target: GitOpen::Browser(Some(TerminalId(9))),
            another: true,
        },
        "06 00 00 00 3e 01 04 01 09 01",
    );
    assert_bytes(
        &ClientMsg::OpenGit {
            workspace: WorkspaceId(1),
            target: GitOpen::BrowserFolder(WirePath::new("/r").expect("fits")),
            another: false,
        },
        "07 00 00 00 3e 01 05 02 2f 72 00",
    );
    assert_bytes(
        &ClientMsg::GitPage {
            tab: TabId(4),
            page: GitPageView::Browser,
        },
        "03 00 00 00 3f 04 03",
    );
    let mut tab = TabView::default();
    tab.id = TabId::from(4);
    tab.content = TabContentView::Git {
        folder: WirePath::new("/r"),
        source: Some(TerminalId::from(9)),
        page: GitPageView::Changes,
    };
    assert_bytes(&tab, "0d 00 00 00 04 00 01 01 02 2f 72 01 09 01 00 00 00");
}

#[test]
fn git_reads_use_a_separate_request_and_result() {
    use witty_protocol::{GitAnswer, GitQuery};
    assert_bytes(&GitQuery::Reference(7), "02 00 00 00 04 07");
    assert_bytes(
        &GitQuery::Explore(Box::new(witty_protocol::review::explore::Request::Tree {
            at: WireText::cut("a"),
            folder: None,
            page: 2,
            sort: witty_core::git::explore::TreeSort {
                ignore_case: true,
                folders_first: false,
                reverse: true,
            },
        })),
        "09 00 00 00 07 00 01 61 00 02 01 00 01",
    );
    assert_bytes(
        &GitQuery::Editor(witty_protocol::review::PathKey {
            request: 6,
            index: 2,
        }),
        "03 00 00 00 0a 06 02",
    );
    // Protocol 52 appends remote HEAD pairs to the snapshot after more_commits.
    assert_bytes(
        &GitAnswer::Snapshot(Box::new(witty_protocol::GitSnapshot {
            remote_heads: [(WireText::cut("r"), WireText::cut("b"))].into(),
            ..Default::default()
        })),
        "26 00 00 00 00 01 01 01 05 01 01 01 05 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 01 01 72 01 62",
    );
    assert_bytes(&GitAnswer::Moved(true), "02 00 00 00 05 01");
    assert_bytes(
        &ClientMsg::GitRead {
            workspace: WorkspaceId(2),
            tab: TabId(3),
            request: 7,
            generation: 6,
            query: GitQuery::File {
                row: 2,
                staged: true,
            },
        },
        "08 00 00 00 40 02 03 07 06 02 02 01",
    );
    assert_bytes(
        &ServerMsg::GitResult {
            workspace: WorkspaceId(2),
            tab: TabId(3),
            request: 7,
            answer: GitAnswer::Preview {
                text: witty_protocol::WireText::cut("x"),
                truncated: false,
            },
        },
        "08 00 00 00 23 02 03 07 01 01 78 00",
    );
}

#[test]
fn git_writes_confirm_server_ids_and_secrets_have_no_debug_representation() {
    use witty_protocol::{
        WireText,
        write::{Command, Event, Request, extensions, local, recovery, remote, rewrite},
    };
    let action = |command| ClientMsg::GitAction {
        workspace: WorkspaceId(2),
        tab: TabId(3),
        request: 7,
        generation: 6,
        command: Box::new(command),
    };
    assert_bytes(
        &action(Command::Confirm(8)),
        "07 00 00 00 43 02 03 07 06 01 08",
    );
    assert_bytes(
        &action(Command::Prepare(Request::Remote(Box::new(
            remote::Request::Inspect,
        )))),
        "08 00 00 00 43 02 03 07 06 00 03 01",
    );
    assert_bytes(
        &remote::Request::Preferences(remote::Preferences::default()),
        "0a 00 00 00 08 01 01 01 05 01 01 01 05 00",
    );
    assert_bytes(
        &witty_protocol::write::stage::Request::TrashRepository(
            witty_protocol::review::PathKey::status(6, 2, false),
        ),
        "03 00 00 00 04 06 02",
    );
    assert_bytes(
        &witty_protocol::write::stage::Action::DeleteFolder(2),
        "02 00 00 00 04 02",
    );
    for (request, bytes) in [
        (
            Request::Rewrite(Box::new(rewrite::Request::Inspect(WireText::cut("a")))),
            "04 00 00 00 04 00 01 61",
        ),
        (
            Request::Recovery(Box::new(recovery::Request::Log)),
            "02 00 00 00 05 05",
        ),
        (
            Request::Extensions(Box::new(extensions::Request::Parent)),
            "02 00 00 00 06 00",
        ),
        (
            Request::Local(Box::new(local::Request::Read(local::Document::Ignore))),
            "03 00 00 00 07 00 01",
        ),
    ] {
        assert_bytes(&request, bytes);
    }
    let reply = action(Command::Reply {
        operation: 8,
        challenge: 2,
        answer: Some(WireText::cut("test-only-secret")),
    });
    assert!(!format!("{reply:?}").contains("test-only-secret"));
    assert_bytes(
        &ServerMsg::GitEvent {
            workspace: WorkspaceId(2),
            tab: TabId(3),
            request: 7,
            operation: 8,
            event: Box::new(Event::Progress(WireText::cut("x"))),
        },
        "08 00 00 00 24 02 03 07 08 00 01 78",
    );
}

#[test]
fn git_change_notices_name_only_the_attached_snapshot() {
    assert_bytes(
        &ServerMsg::GitChanged {
            workspace: WorkspaceId(2),
            tab: TabId(3),
            generation: 7,
        },
        "04 00 00 00 25 02 03 07",
    );
    assert_bytes(
        &ServerMsg::GitExpired {
            workspace: WorkspaceId(2),
            tab: TabId(3),
            generation: 7,
        },
        "04 00 00 00 26 02 03 07",
    );
}

#[test]
fn resize_includes_the_windows_physical_cell_size() {
    assert_bytes(
        &ClientMsg::Resize {
            term: TerminalId(1),
            cols: 80,
            rows: 24,
            cell_px: Some((9, 18)),
        },
        "07 00 00 00 04 01 50 18 01 09 12",
    );
    assert_bytes(
        &ClientMsg::Resize {
            term: TerminalId(1),
            cols: 80,
            rows: 24,
            cell_px: None,
        },
        "05 00 00 00 04 01 50 18 00",
    );
}

#[test]
fn window_theme_preference_is_pinned() {
    assert_bytes(
        &ClientMsg::DesktopTheme { light: Some(true) },
        "03 00 00 00 4b 01 01",
    );
}

#[test]
fn visible_images_are_pinned() {
    use witty_protocol::{ImageBytes, ImageFormat, ImagePlacement, ImageSnapshot, ImageSource};
    let image = ImageSource {
        animation: None,
        id: 1,
        format: ImageFormat::Rgb,
        width: 1,
        height: 1,
        compressed: false,
        data: ImageBytes::try_new([255, 0, 0].as_slice().into()).expect("one pixel"),
    };
    let at = ImagePlacement {
        source: 1,
        row: -1,
        col: 2,
        cols: 3,
        rows: 4,
        z: 0,
        crop: None,
        offset: [0, 0],
        dest_px: None,
    };
    let snapshot = ImageSnapshot {
        sources: [image].into(),
        placements: [at].into(),
    };
    assert_bytes(
        &snapshot,
        "16 00 00 00 01 01 00 01 01 00 03 ff 00 00 00 01 01 01 04 03 04 00 00 00 00 00",
    );
    assert!(
        snapshot.sources[0]
            .data
            .ptr_eq(&snapshot.clone().sources[0].data)
    );
    let bytes = framed(&snapshot);
    assert_eq!(
        postcard::from_bytes::<ImageSnapshot>(&bytes[4..]).expect("decode"),
        snapshot
    );
    for i in [1, 3, 4, 12, 15, 16] {
        let mut invalid = bytes[4..].to_vec();
        invalid[i] = 0;
        assert!(
            postcard::from_bytes::<ImageSnapshot>(&invalid).is_err(),
            "byte {i}"
        );
    }
}

#[test]
fn clipboard_write_carries_the_answered_question_or_none() {
    let term = TerminalId::from(7);
    assert_bytes(
        &ServerMsg::ClipboardQuestion {
            term,
            request: 3,
            bytes: 2,
        },
        "04 00 00 00 2a 07 03 02",
    );
    assert_bytes(
        &ClientMsg::ClipboardAnswer {
            request: 3,
            allow: true,
        },
        "03 00 00 00 4a 03 01",
    );
    assert_bytes(
        &ServerMsg::ClipboardWrite {
            term,
            request: Some(3),
            text: WireText::cut("hi"),
        },
        "07 00 00 00 2b 07 01 03 02 68 69",
    );
    // The settings allow the write: no question.
    assert_bytes(
        &ServerMsg::ClipboardWrite {
            term,
            request: None,
            text: WireText::cut("hi"),
        },
        "06 00 00 00 2b 07 00 02 68 69",
    );
}

#[test]
fn shell_navigation() {
    assert_bytes(&SpanKind::PreviousPrompt, "01 00 00 00 02");
    assert_bytes(&SpanKind::NextPrompt, "01 00 00 00 03");
    assert_bytes(&SpanKind::CommandPrompt, "01 00 00 00 04");
    assert_bytes(&SpanKind::CommandOutput, "01 00 00 00 05");
    assert_bytes(&SpanKind::LastCommandOutput, "01 00 00 00 06");
    assert_bytes(&SpanKind::PreviousFailed, "01 00 00 00 07");
    assert_bytes(
        &ClientMsg::ScrollToTop {
            term: TerminalId::from(7),
            at: Pos::new(ScreenView::Primary, 300, 5),
        },
        "06 00 00 00 4c 07 00 ac 02 05",
    );
}

#[test]
fn file_drops_and_quick_select_are_pinned() {
    let term = TerminalId::from(7);
    let top = Pos::new(ScreenView::Primary, 2, 0);
    assert_bytes(
        &ClientMsg::DropPaths {
            term,
            text: WireText::cut("'/a'"),
        },
        "07 00 00 00 4d 07 04 27 2f 61 27",
    );
    assert_bytes(
        &ClientMsg::QuickSelect {
            patterns: [WireText::cut("T")].into(),
            term,
            request: 1,
            top,
        },
        "09 00 00 00 4e 07 01 00 02 00 01 01 54",
    );
    let found = witty_protocol::QuickMatchView {
        range: PosRange::new(top, Pos::new(ScreenView::Primary, 2, 5)),
        link: true,
    };
    assert_bytes(
        &ServerMsg::QuickMatches {
            term,
            request: 1,
            matches: [found].into(),
        },
        "0b 00 00 00 2c 07 01 01 00 02 00 00 02 05 01",
    );
}

#[test]
fn terminal_colors_and_colored_curly_underlines_are_pinned() {
    let mut c = witty_protocol::ScreenColors::default();
    c.background = Some([3, 5, 7]);
    c.indexed = [(200, [10, 20, 30])].into();
    c.reverse = true;
    assert_bytes(&c, "0e 00 00 00 00 01 03 05 07 00 00 00 01 c8 0a 14 1e 01");
    let mut s = Style::default();
    s.flags = flags::UNDERLINE | flags::CURLY;
    s.underline_color = Color::Indexed(200);
    assert_bytes(&s, "06 00 00 00 00 00 01 c8 84 04");
}

#[test]
fn terminal_progress_states_are_pinned() {
    use witty_protocol::ProgressView;
    assert_bytes(&ProgressView::Running(Some(100)), "03 00 00 00 00 01 64");
    assert_bytes(&ProgressView::Running(None), "02 00 00 00 00 00");
    assert_bytes(&ProgressView::Paused(Some(0)), "03 00 00 00 01 01 00");
    assert_bytes(&ProgressView::Error(None), "02 00 00 00 02 00");
}

#[test]
fn messages_between_agents_are_pinned() {
    use witty_protocol::{
        AgentMessageView, DeliveryView, KindChangeView, KindView, MessagesStateView, MessagesView,
        PairView, PartyView, UndeliveredView,
    };
    let term = TerminalId(7);
    assert_bytes(
        &ClientMsg::SubscribeMessages { on: true },
        "02 00 00 00 4f 01",
    );
    assert_bytes(
        &ClientMsg::SetPairStopped {
            a: 1,
            b: 2,
            stopped: true,
        },
        "04 00 00 00 50 01 02 01",
    );
    assert_bytes(&ClientMsg::DiscardMessage { id: 9 }, "02 00 00 00 51 09");
    assert_bytes(
        &ClientMsg::SetTerminalMessages { term, on: false },
        "03 00 00 00 52 07 00",
    );
    assert_bytes(
        &ClientMsg::SetAgentMessages {
            adapter: WireText::cut("c"),
            on: true,
        },
        "04 00 00 00 53 01 63 01",
    );
    let party = |id, name, term| PartyView {
        id,
        name: WireName::cut(name),
        agent: WireName::cut("C"),
        term,
    };
    let feed = ServerMsg::AgentMessages {
        reset: true,
        messages: [AgentMessageView {
            id: 9,
            from: party(1, "A", Some(term)),
            to: party(2, "B", None),
            text: WireText::cut("hi"),
            at_unix_ms: 5,
            state: DeliveryView::Failed(UndeliveredView::NotAllowed),
        }]
        .into(),
        dropped: [3].into(),
        pairs: [PairView {
            a: 1,
            b: 2,
            stopped: false,
            asking: Some(term),
            without_user: Some(6),
        }]
        .into(),
        kinds: [KindView {
            adapter: WireText::cut("c"),
            name: WireName::cut("C"),
            on: true,
            change: None,
        }]
        .into(),
    };
    assert_bytes(
        &feed,
        "28 00 00 00 2d 01 01 09 01 01 41 01 43 01 07 02 01 42 01 43 00 02 68 69 05 04 03 01 03 01 01 02 00 01 07 01 06 01 01 63 01 43 01 00",
    );
    assert_bytes(&UndeliveredView::AgentExited, "01 00 00 00 05");
    assert_bytes(&UndeliveredView::Unanswered, "01 00 00 00 06");
    for (change, bytes) in [
        (KindChangeView::TurningOn, "05 00 00 00 00 00 00 01 00"),
        (KindChangeView::TurningOff, "05 00 00 00 00 00 00 01 01"),
    ] {
        let mut kind = KindView::default();
        kind.change = Some(change);
        assert_bytes(&kind, bytes);
    }
    let messages = MessagesView {
        count: 2,
        state: MessagesStateView::NotYet {
            why: WireText::cut("w"),
        },
        asking: Some(WireName::cut("B")),
        question: 6,
    };
    assert_bytes(&messages, "08 00 00 00 02 04 01 77 01 01 42 06");
    let restart = MessagesStateView::NeedsRestart {
        command: WireText::cut("x"),
        other_tab: true,
    };
    assert_bytes(&restart, "04 00 00 00 03 01 78 01");
}
