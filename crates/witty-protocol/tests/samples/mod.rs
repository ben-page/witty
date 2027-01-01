//! One sample of every variant of every enum `witty-protocol` puts on the wire.
//!
//! Each `fn` yields a [`WireEnum`]: the enum's name, its literal index table (variant name to the index postcard
//! writes, ADR-0029: new variants only, at the end) and at least one sample per variant. `tests/roundtrip.rs`
//! checks the samples against the table.
//!
//! Adding a variant means adding it to the table and a sample here. Each `WireEnum` also carries [`Labels`]: an
//! exhaustive `match` from each variant to its label, so a variant added to the enum without a row here fails to
//! compile, and `tests/roundtrip.rs` checks the labels against the table and the samples. A variant without a sample
//! also fails at run time, because the first index past the table no longer fails to decode.

use witty_protocol::{
    ActivityEntryView, AttachTo, AttentionView, BranchView, CaseMode, ClientEnv, ClientMsg,
    ClientPrefs, CloseTarget, Color, ConsentAbout, ConsentChoice, ConsentKindView, ConsentView,
    ContextView, CrashProtectionOffView, CursorShape, Direction, EncodedRow, EntryStateView,
    GitAnswer, GitOpen, GitPageView, GitQuery, GitRefKind, HandoffRequest, KeyCode, KeyEvent,
    KeyKind, KeyName, LaunchCwd, LaunchPlace, LaunchSpec, LayoutNode, LayoutView, LinkTargetView,
    LinkView, Modes, MouseEvent, MouseKind, MouseMode, NotificationView, NotifySourceView,
    OccasionView, OverviewRequest, OverviewTab, OverviewTerminal, OverviewView, OverviewWorkspace,
    PatternKind, PlacedView, Pos, PosRange, ProgressView, Run, ScratchView, ScreenView, SearchFrom,
    SearchOutcome, SearchQuery, ServerMsg, SessionId, SessionView, SpanKind, SplitDir, StatusView,
    Style, TabContentView, TabId, TabView, TermUpdate, TerminalId, TerminalView, UrgencyView,
    WindowId, WindowModeView, WireText, WorkspaceId, WorkspaceSummary, WorkspaceTarget,
    WorkspaceView,
};
use witty_protocol::{
    AgentMessageView, DeliveryView, KindChangeView, KindView, MessagesStateView, MessagesView,
    PairView, PartyView, UndeliveredView,
};

/// An enum's index table and its samples.
pub struct WireEnum<T> {
    /// The enum's name, for failure messages.
    pub name: &'static str,
    /// Every variant, in declaration order, with the index it has on the wire.
    pub pins: &'static [(&'static str, u32)],
    /// Samples labelled with their variant's name; a variant with a payload may have several.
    pub samples: Vec<(&'static str, T)>,
    /// The variant's label for any value, from an exhaustive `match`.
    pub labels: Labels<T>,
}

/// An exhaustive `match` from each variant of an enum to its label, and every label in the order of its arms.
pub struct Labels<T> {
    /// The label of `value`'s variant.
    pub label: fn(&T) -> &'static str,
    /// Every label, one per arm.
    pub all: &'static [&'static str],
}

/// Builds [`Labels`] from `pattern => "Label"` arms. The `match` names every variant, so a variant added to the enum
/// without an arm here fails to compile.
macro_rules! labels {
    ($ty:ty, [$($pat:pat => $label:literal),+ $(,)?]) => {{
        fn label(value: &$ty) -> &'static str {
            match value {
                $($pat => $label),+
            }
        }
        Labels {
            label,
            all: &[$($label),+],
        }
    }};
}

fn term(n: u64) -> TerminalId {
    TerminalId::from(n)
}

fn tab(n: u64) -> TabId {
    TabId::from(n)
}

fn workspace_id(n: u64) -> WorkspaceId {
    WorkspaceId::from(n)
}

fn at(line: u64, offset: u32) -> Pos {
    Pos::new(ScreenView::Primary, line, offset)
}

fn range() -> PosRange {
    PosRange::new(at(4, 3), at(6, 9))
}

fn query() -> SearchQuery {
    SearchQuery::new(witty_protocol::WireText::cut("a.c"), at(4, 3))
}

fn full_spec() -> LaunchSpec {
    let mut spec = LaunchSpec::default();
    spec.profile = witty_protocol::WireName::cut("Claude Code here");
    spec.command = [WireText::cut("claude"), WireText::cut("--resume")].into();
    spec.cwd = LaunchCwd::FromTerminal(term(3));
    spec.env = [(WireText::cut("FOO"), WireText::cut("bar"))].into();
    spec.shell_integration = true;
    spec.agent = Some(witty_protocol::WireText::cut("claude-code"));
    spec
}

fn full_env() -> ClientEnv {
    let mut env = ClientEnv::default();
    env.display = Some(witty_protocol::WireText::cut(":0"));
    env.wayland_display = Some(witty_protocol::WireText::cut("wayland-0"));
    env.ssh_auth_sock = Some(witty_protocol::WireText::cut("/run/ssh.sock"));
    env.session_bus = Some(witty_protocol::WireText::cut("unix:path=/run/bus"));
    env
}

fn attach(to: AttachTo, launch: Option<LaunchSpec>) -> ClientMsg {
    ClientMsg::Attach {
        to,
        launch,
        env: Box::default(),
    }
}

/// Builds a [`WireEnum`] from `("Name", index, pattern => sample)` rows, one per variant; the patterns make its
/// [`Labels`].
macro_rules! wire_enum {
    ($fn_name:ident, $ty:ty, [$(($variant:literal, $index:literal, $pat:pat => $sample:expr)),+ $(,)?]) => {
        #[doc = concat!("`", stringify!($ty), "`: one sample per variant.")]
        pub fn $fn_name() -> WireEnum<$ty> {
            WireEnum {
                name: stringify!($ty),
                pins: &[$(($variant, $index)),+],
                samples: vec![$(($variant, $sample)),+],
                labels: labels!($ty, [$($pat => $variant),+]),
            }
        }
    };
}

fn terminal_view() -> TerminalView {
    let mut context = ContextView::default();
    context.repo = witty_protocol::WirePath::new("/r/.git").expect("fits");
    context.repo_name = witty_protocol::WireName::cut("r");
    context.worktree = Some(witty_protocol::WirePath::new("/r/wt").expect("fits"));
    context.branch = BranchView::Named(witty_protocol::WireName::cut("main"));
    let mut agent = witty_protocol::AgentView::default();
    agent.adapter = witty_protocol::WireText::cut("claude-code");
    agent.name = witty_protocol::WireName::cut("Claude Code");
    agent.icon = Some([[1, 2, 3, 4]; 8]);
    agent.title = Some(witty_protocol::WireName::cut("fix the bug"));
    agent.session_id = Some(witty_protocol::WireText::cut("s-1"));
    agent.messages = MessagesView {
        count: 3,
        state: MessagesStateView::On,
        asking: Some(witty_protocol::WireName::cut("Price API")),
        question: 4,
    };
    let mut view = TerminalView::default();
    view.id = term(3);
    view.context = Some(context);
    view.status = StatusView::Working;
    view.progress = Some(ProgressView::Running(Some(100)));
    view.status_msg = Some(witty_protocol::WireText::cut("busy"));
    view.agent = Some(agent);
    view.profile = Some(witty_protocol::WireName::cut("Claude Code here"));
    view.held_command = Some(witty_protocol::WireText::cut("npm run dev"));
    view.place = Some(witty_protocol::PlaceView {
        label: witty_protocol::WireName::cut("staging"),
        heading: witty_protocol::WireName::cut("staging (psql)"),
    });
    view
}

fn workspace_view() -> WorkspaceView {
    let mut layout = LayoutView::default();
    layout.nodes = [
        LayoutNode::Split {
            dir: SplitDir::Right,
            ratio: 0.25,
        },
        LayoutNode::Leaf(term(1)),
        LayoutNode::Leaf(term(2)),
    ]
    .into();
    let mut tab_view = TabView::default();
    tab_view.id = tab(1);
    tab_view.title = witty_protocol::WireName::cut("zsh");
    tab_view.content = TabContentView::Terminals {
        layout,
        focused: term(2),
    };
    tab_view.status = StatusView::NeedsYou;
    tab_view.custom_title = true;
    let mut scratch = ScratchView::default();
    scratch.term = term(9);
    scratch.shown = true;
    let mut ws = WorkspaceView::default();
    ws.id = workspace_id(1);
    ws.name = witty_protocol::WireName::cut("workspace-1");
    ws.tabs = [tab_view].into();
    ws.scratch = Some(scratch);
    ws.terminals = [terminal_view(), TerminalView::default()].into();
    ws.resize_after_return = [term(3)].into();
    ws.repo = Some(witty_protocol::WirePath::new("/r/.git").expect("fits"));
    ws
}

fn term_update() -> TermUpdate {
    let mut style = Style::default();
    style.fg = Color::Rgb(1, 2, 3);
    style.bg = Color::Indexed(4);
    style.flags = witty_protocol::flags::BOLD
        | witty_protocol::flags::OVERLINE
        | witty_protocol::flags::WIDE
        | witty_protocol::flags::UNDERLINE
        | witty_protocol::flags::CURLY;
    style.underline_color = Color::Indexed(197);
    let mut run = Run::default();
    run.style = style;
    run.text = "日e".into();
    let mut row = EncodedRow::default();
    row.index = 2;
    row.runs = vec![run];
    row.zerowidth = vec![(2, "\u{301}".into())];
    let mut modes = Modes::default();
    modes.app_cursor = true;
    modes.app_keypad = true;
    modes.bracketed_paste = true;
    modes.alt_screen = true;
    modes.mouse = MouseMode::Drag;
    modes.sgr_mouse = true;
    modes.focus_events = true;
    let mut update = TermUpdate::default();
    update.term = term(1);
    update.seq = 77;
    update.cols = 80;
    update.rows = 24;
    update.changed = vec![row];
    update.full = true;
    let mut colors = witty_protocol::ScreenColors::default();
    colors.background = Some([14, 15, 16]);
    colors.indexed = [(197, [13, 128, 240])].into();
    colors.reverse = true;
    update.colors = Some(Box::new(colors));
    update.cursor.row = 1;
    update.cursor.col = 2;
    update.cursor.visible = true;
    update.cursor.shape = CursorShape::Beam;
    update.modes = modes;
    update.viewport_offset = 12;
    update.history = 3400;
    update.row_starts = Some(
        (0..24)
            .map(|r| Pos::new(ScreenView::Alternate, 90 + r, 0))
            .collect(),
    );
    update.oldest = Pos::new(ScreenView::Alternate, 7, 3);
    update.failed_rows = Some(vec![3, 4]);
    update
}

fn overview_view() -> OverviewView {
    let mut overview_term = OverviewTerminal::default();
    overview_term.view = terminal_view();
    overview_term.view.title = witty_protocol::WireName::cut("zsh");
    overview_term.view.cwd = Some(witty_protocol::WirePath::new("/home").expect("fits"));
    overview_term.attention = AttentionView::Watched;
    overview_term.looking = true;
    overview_term.busy = true;
    let mut overview_tab = OverviewTab::default();
    overview_tab.id = tab(4);
    overview_tab.title = witty_protocol::WireName::cut("tab");
    overview_tab.status = StatusView::Done;
    overview_tab.terminals = [overview_term.clone()].into();
    let mut overview_ws = OverviewWorkspace::default();
    overview_ws.id = WorkspaceId::from(1);
    overview_ws.name = witty_protocol::WireName::cut("one");
    overview_ws.window = Some(WindowId::from(2));
    overview_ws.detached_at_unix = Some(1_700_000_000);
    overview_ws.active_tab = 1;
    overview_ws.tabs = [overview_tab].into();
    overview_ws.scratch_terminal = Some(overview_term);
    let mut view = OverviewView::default();
    view.workspaces = [overview_ws, OverviewWorkspace::default()].into();
    view.desktop.checked = true;
    view.desktop.tray_host = true;
    view.truncated = true;
    view.crash_protection_off = Some(CrashProtectionOffView::KeeperLost);
    view
}

fn activity_entry(id: u64, state: EntryStateView) -> ActivityEntryView {
    let mut entry = ActivityEntryView::default();
    entry.id = id;
    entry.command = witty_protocol::WireText::cut("cargo test");
    entry.state = state;
    entry.started_unix_ms = Some(1_700_000_000_000);
    entry.output_bytes = 12;
    entry.output_truncated = true;
    entry
}

fn notification() -> NotificationView {
    let mut n = NotificationView::default();
    n.term = term(2);
    n.source = NotifySourceView::Osc777;
    n.body = witty_protocol::WireChars::cut("done");
    n.urgency = Some(UrgencyView::Low);
    n.occasion = Some(OccasionView::Invisible);
    n
}

fn mouse_event() -> MouseEvent {
    let mut event = MouseEvent::default();
    event.kind = MouseKind::WheelUp;
    event.button = 1;
    event.col = 3;
    event.row = 4;
    event.mods = 5;
    event
}

/// `ClientMsg`: every client message.
#[allow(clippy::too_many_lines)]
pub fn client_msg() -> WireEnum<ClientMsg> {
    let m = |name, msg| (name, msg);
    let mut prefs = ClientPrefs::default();
    prefs.window_mode = WindowModeView::Switcher;
    prefs.auto_workspace_per_repo = true;
    let samples = vec![
        m(
            "Hello",
            ClientMsg::Hello {
                proto: 1,
                client_version: "0.1.0".into(),
            },
        ),
        m("Pace", ClientMsg::Pace { refresh_hz: 144.0 }),
        m(
            "FrameDone",
            ClientMsg::FrameDone {
                seq: 9,
                draw_ms: 1.5,
            },
        ),
        m(
            "Paste",
            ClientMsg::Paste {
                term: term(1),
                text: witty_protocol::WireText::cut("héllo"),
            },
        ),
        m(
            "Resize",
            ClientMsg::Resize {
                term: term(1),
                cols: 80,
                rows: 24,
                cell_px: Some((9, 18)),
            },
        ),
        m(
            "Scroll",
            ClientMsg::Scroll {
                term: term(1),
                delta: -5,
            },
        ),
        m(
            "ScrollToBottom",
            ClientMsg::ScrollToBottom { term: term(2) },
        ),
        m(
            "Mouse",
            ClientMsg::Mouse {
                term: term(1),
                event: mouse_event(),
            },
        ),
        m(
            "NewTab",
            ClientMsg::NewTab {
                cwd_from: Some(term(3)),
            },
        ),
        m("NewTab", ClientMsg::NewTab { cwd_from: None }),
        m(
            "Split",
            ClientMsg::Split {
                term: term(1),
                dir: SplitDir::Down,
            },
        ),
        m("CloseTerminal", ClientMsg::CloseTerminal { term: term(1) }),
        m("CloseTab", ClientMsg::CloseTab { tab: tab(4) }),
        m("Focus", ClientMsg::Focus { term: term(2) }),
        m("SelectTab", ClientMsg::SelectTab { tab: tab(2) }),
        m("MoveTab", ClientMsg::MoveTab { tab: tab(5), to: 3 }),
        m(
            "RenameTab",
            ClientMsg::RenameTab {
                tab: tab(4),
                title: Some(witty_protocol::WireName::cut("build")),
            },
        ),
        m(
            "RenameTab",
            ClientMsg::RenameTab {
                tab: tab(4),
                title: None,
            },
        ),
        m(
            "ReopenClosed",
            ClientMsg::ReopenClosed {
                session: SessionId::from(8),
                rerun: true,
                launch: None,
            },
        ),
        m(
            "ReopenClosed",
            ClientMsg::ReopenClosed {
                session: SessionId::from(8),
                rerun: false,
                launch: Some(full_spec()),
            },
        ),
        m("QuitAll", ClientMsg::QuitAll),
        m("Detach", ClientMsg::Detach),
        m(
            "SetRatio",
            ClientMsg::SetRatio {
                tab: tab(4),
                a: term(1),
                b: term(2),
                ratio: 0.3,
            },
        ),
        m("Attach", attach(AttachTo::Default, None)),
        m(
            "Attach",
            attach(
                AttachTo::NewWorkspace {
                    cwd_from: None,
                    name: None,
                },
                Some(full_spec()),
            ),
        ),
        m("Attach", attach(AttachTo::Workspace(workspace_id(7)), None)),
        m(
            "Attach",
            attach(
                AttachTo::NewWorkspace {
                    cwd_from: Some(term(3)),
                    name: Some(
                        witty_protocol::WireName::try_new("w".repeat(256)).expect("at the cap"),
                    ),
                },
                None,
            ),
        ),
        m("Attach", attach(AttachTo::Overview, None)),
        m(
            "Attach",
            attach(AttachTo::Tray { launch_token: None }, None),
        ),
        m(
            "Attach",
            attach(
                AttachTo::Tray {
                    launch_token: Some(
                        witty_protocol::WireToken::try_new("0123456789abcdef0123456789abcdef")
                            .expect("a valid token"),
                    ),
                },
                None,
            ),
        ),
        m(
            "Attach",
            ClientMsg::Attach {
                to: AttachTo::Handoff {
                    request: HandoffRequest::Raise,
                    activation_token: Some(
                        witty_protocol::WireToken::try_new("tok").expect("a valid token"),
                    ),
                },
                launch: None,
                env: Box::new(full_env()),
            },
        ),
        m(
            "MoveTabToNewWindow",
            ClientMsg::MoveTabToNewWindow { tab: tab(4) },
        ),
        m("DropTabOutside", ClientMsg::DropTabOutside { tab: tab(4) }),
        m(
            "ClaimDroppedTab",
            ClientMsg::ClaimDroppedTab {
                tab: tab(4),
                index: Some(2),
            },
        ),
        m(
            "ClaimDroppedTab",
            ClientMsg::ClaimDroppedTab {
                tab: tab(4),
                index: None,
            },
        ),
        m("ToggleScratch", ClientMsg::ToggleScratch),
        m("PromoteScratch", ClientMsg::PromoteScratch),
        m(
            "Launch",
            ClientMsg::Launch {
                spec: full_spec(),
                place: LaunchPlace::Split {
                    term: term(2),
                    dir: SplitDir::Down,
                },
            },
        ),
        m(
            "Launch",
            ClientMsg::Launch {
                spec: LaunchSpec::default(),
                place: LaunchPlace::NewTab,
            },
        ),
        m("SetPrefs", ClientMsg::SetPrefs(prefs)),
        m("SetPrefs", ClientMsg::SetPrefs(ClientPrefs::default())),
        m(
            "SwitchWorkspace",
            ClientMsg::SwitchWorkspace {
                to: AttachTo::Workspace(workspace_id(7)),
                launch: None,
            },
        ),
        m(
            "SwitchWorkspace",
            ClientMsg::SwitchWorkspace {
                to: AttachTo::NewWorkspace {
                    cwd_from: None,
                    name: None,
                },
                launch: Some(full_spec()),
            },
        ),
        m(
            "RenameWorkspace",
            ClientMsg::RenameWorkspace {
                workspace: workspace_id(7),
                name: witty_protocol::WireName::cut("witty"),
            },
        ),
        m(
            "MoveTabToWorkspace",
            ClientMsg::MoveTabToWorkspace {
                tab: tab(3),
                to: WorkspaceTarget::Existing(workspace_id(2)),
            },
        ),
        m(
            "MoveTabToWorkspace",
            ClientMsg::MoveTabToWorkspace {
                tab: tab(3),
                to: WorkspaceTarget::New,
            },
        ),
        m(
            "MoveTerminalToWorkspace",
            ClientMsg::MoveTerminalToWorkspace {
                term: term(5),
                to: WorkspaceTarget::Repo,
            },
        ),
        m("MarkSeen", ClientMsg::MarkSeen { term: term(3) }),
        m(
            "ActivityOutput",
            ClientMsg::ActivityOutput {
                term: term(3),
                entry: 77,
            },
        ),
        m(
            "Consent",
            ClientMsg::Consent {
                adapter: witty_protocol::WireText::cut("claude-code"),
                about: ConsentAbout::Messages { question: 7 },
                choice: ConsentChoice::NotNow,
            },
        ),
        m(
            "SubscribeOverview",
            ClientMsg::SubscribeOverview { on: true },
        ),
        m(
            "Preview",
            ClientMsg::Preview {
                term: Some(term(4)),
            },
        ),
        m("Preview", ClientMsg::Preview { term: None }),
        m(
            "Reveal",
            ClientMsg::Reveal {
                term: term(7),
                activation_token: Some(
                    witty_protocol::WireToken::try_new("tok").expect("a valid token"),
                ),
            },
        ),
        m(
            "Reveal",
            ClientMsg::Reveal {
                term: term(7),
                activation_token: None,
            },
        ),
        m(
            "SetAttention",
            ClientMsg::SetAttention {
                term: term(7),
                attention: AttentionView::Watched,
            },
        ),
        m("WindowFocused", ClientMsg::WindowFocused { focused: true }),
        m(
            "ShowOverview",
            ClientMsg::ShowOverview {
                activation_token: Some(
                    witty_protocol::WireToken::try_new("tok").expect("a valid token"),
                ),
                request: OverviewRequest::ConfirmQuitAll,
            },
        ),
        m(
            "ShowOverview",
            ClientMsg::ShowOverview {
                activation_token: None,
                request: OverviewRequest::Show,
            },
        ),
        m(
            "DesktopServices",
            ClientMsg::DesktopServices {
                tray_host: true,
                notification_service: false,
                hint: Some(witty_protocol::WireText::cut("no tray host")),
            },
        ),
        m(
            "Key",
            ClientMsg::Key {
                term: term(1),
                event: KeyEvent::new(KeyCode::Named(KeyName::PageUp), KeyKind::Repeat),
            },
        ),
        m(
            "Text",
            ClientMsg::Text {
                term: term(1),
                text: witty_protocol::WireText::cut("日本"),
            },
        ),
        m(
            "FocusReport",
            ClientMsg::FocusReport {
                term: term(1),
                focused: false,
            },
        ),
        m(
            "SelectRange",
            ClientMsg::SelectRange {
                term: term(1),
                range: range(),
                block: true,
            },
        ),
        m(
            "Span",
            ClientMsg::Span {
                term: term(1),
                request: 2,
                at: at(4, 3),
                kind: SpanKind::Word,
                word_chars: witty_protocol::WireText::cut("-_"),
            },
        ),
        m(
            "Search",
            ClientMsg::Search {
                term: term(1),
                request: 3,
                query: query(),
            },
        ),
        m(
            "SearchVisible",
            ClientMsg::SearchVisible {
                term: term(1),
                request: 4,
                query: query(),
                within: range(),
            },
        ),
        m(
            "ScrollTo",
            ClientMsg::ScrollTo {
                term: term(1),
                at: at(4, 3),
            },
        ),
        m(
            "ScrollToOffset",
            ClientMsg::ScrollToOffset {
                term: term(1),
                offset: 42,
            },
        ),
        m("MarkAllSeen", ClientMsg::MarkAllSeen),
        m(
            "OpenLayout",
            ClientMsg::OpenLayout {
                workspace: workspace_id(2),
                name: witty_protocol::WireName::cut("Build"),
                nodes: [witty_protocol::LayoutLaunch::Pane {
                    layer: None,
                    spec: Box::default(),
                    activity: true,
                }]
                .into(),
            },
        ),
        m(
            "ArrangePane",
            ClientMsg::ArrangePane {
                tab: tab(2),
                term: term(3),
                action: witty_protocol::PaneAction::StackWith(term(4)),
            },
        ),
        m(
            "Broadcast",
            ClientMsg::Broadcast {
                tab: tab(2),
                focused: term(3),
                members: [
                    (term(3), witty_protocol::BroadcastChoice::Selected),
                    (term(4), witty_protocol::BroadcastChoice::Selected),
                ]
                .into(),
                input: witty_protocol::BroadcastInput::Text(witty_protocol::WireText::cut(
                    "a".to_owned(),
                )),
            },
        ),
        m(
            "SwapPanes",
            ClientMsg::SwapPanes {
                tab: tab(1),
                first: term(2),
                second: term(3),
            },
        ),
        m("PromotePane", ClientMsg::PromotePane { term: term(3) }),
        m(
            "EndWorkspace",
            ClientMsg::EndWorkspace {
                workspace: workspace_id(7),
            },
        ),
        m(
            "RaiseWorkspace",
            ClientMsg::RaiseWorkspace {
                workspace: workspace_id(7),
                activation_token: Some(
                    witty_protocol::WireToken::try_new("tok").expect("a valid token"),
                ),
            },
        ),
        m(
            "RaiseWorkspace",
            ClientMsg::RaiseWorkspace {
                workspace: workspace_id(7),
                activation_token: None,
            },
        ),
        m(
            "AnswerHeld",
            ClientMsg::AnswerHeld {
                term: term(3),
                run: true,
            },
        ),
        m(
            "MoveTerminalToNewWindow",
            ClientMsg::MoveTerminalToNewWindow { term: term(3) },
        ),
        m(
            "LinkAt",
            ClientMsg::LinkAt {
                term: term(1),
                request: 9,
                at: Pos::new(ScreenView::Alternate, 4, 3),
            },
        ),
        m("Sync", ClientMsg::Sync { id: 300 }),
        m(
            "PasteRaw",
            ClientMsg::PasteRaw {
                term: term(1),
                text: witty_protocol::WireText::cut("a\u{1}b"),
            },
        ),
        m("RescanInstalled", ClientMsg::RescanInstalled),
        m("SetWittyMode", ClientMsg::SetWittyMode { on: false }),
        m(
            "CloseUnlessRunning",
            ClientMsg::CloseUnlessRunning(CloseTarget::Terminal(term(1))),
        ),
        m(
            "OpenGit",
            ClientMsg::OpenGit {
                workspace: workspace_id(1),
                target: GitOpen::Terminal(term(1)),
                another: false,
            },
        ),
        m(
            "GitPage",
            ClientMsg::GitPage {
                tab: tab(1),
                page: GitPageView::Changes,
            },
        ),
        m(
            "CreateWorkspaceIn",
            ClientMsg::CreateWorkspaceIn {
                directory: witty_protocol::WirePath::new("/a").expect("fits"),
                name: None,
                launch: None,
            },
        ),
        m(
            "MoveWorkspace",
            ClientMsg::MoveWorkspace {
                workspace: workspace_id(1),
                new_window: true,
            },
        ),
        m(
            "GitAction",
            ClientMsg::GitAction {
                workspace: workspace_id(1),
                tab: tab(1),
                request: 3,
                generation: 2,
                command: Box::new(witty_protocol::write::Command::Confirm(7)),
            },
        ),
        m(
            "GitRead",
            ClientMsg::GitRead {
                workspace: workspace_id(1),
                tab: tab(1),
                request: 1,
                generation: 0,
                query: GitQuery::Refresh,
            },
        ),
        m(
            "Hosting",
            ClientMsg::Hosting {
                workspace: workspace_id(1),
                tab: tab(1),
                request: 1,
                query: Box::new(witty_protocol::hosting::HostingQuery::Discover),
            },
        ),
        m(
            "DesktopTheme",
            ClientMsg::DesktopTheme { light: Some(true) },
        ),
        m(
            "ClipboardAnswer",
            ClientMsg::ClipboardAnswer {
                request: 3,
                allow: true,
            },
        ),
        (
            "DropPaths",
            ClientMsg::DropPaths {
                term: term(1),
                text: WireText::cut("'/a'"),
            },
        ),
        m(
            "QuickSelect",
            ClientMsg::QuickSelect {
                patterns: [witty_protocol::WireText::cut("T-[0-9]+")].into(),
                term: term(1),
                request: 1,
                top: at(4, 3),
            },
        ),
        (
            "SubscribeMessages",
            ClientMsg::SubscribeMessages { on: true },
        ),
        (
            "SetPairStopped",
            ClientMsg::SetPairStopped {
                a: 1,
                b: 2,
                stopped: true,
            },
        ),
        ("DiscardMessage", ClientMsg::DiscardMessage { id: 7 }),
        (
            "SetTerminalMessages",
            ClientMsg::SetTerminalMessages {
                term: term(1),
                on: false,
            },
        ),
        (
            "SetAgentMessages",
            ClientMsg::SetAgentMessages {
                adapter: WireText::cut("codex"),
                on: true,
            },
        ),
        m(
            "ScrollToTop",
            ClientMsg::ScrollToTop {
                term: term(1),
                at: at(4, 3),
            },
        ),
    ];
    WireEnum {
        name: "ClientMsg",
        pins: &[
            ("Hello", 0),
            ("Pace", 1),
            ("FrameDone", 2),
            ("Paste", 3),
            ("Resize", 4),
            ("Scroll", 5),
            ("ScrollToBottom", 6),
            ("Mouse", 7),
            ("NewTab", 8),
            ("Split", 9),
            ("CloseTerminal", 10),
            ("CloseTab", 11),
            ("Focus", 12),
            ("SelectTab", 13),
            ("MoveTab", 14),
            ("RenameTab", 15),
            ("ReopenClosed", 16),
            ("QuitAll", 17),
            ("Detach", 18),
            ("SetRatio", 19),
            ("Attach", 20),
            ("MoveTabToNewWindow", 21),
            ("DropTabOutside", 22),
            ("ClaimDroppedTab", 23),
            ("ToggleScratch", 24),
            ("PromoteScratch", 25),
            ("Launch", 26),
            ("SetPrefs", 27),
            ("SwitchWorkspace", 28),
            ("RenameWorkspace", 29),
            ("MoveTabToWorkspace", 30),
            ("MoveTerminalToWorkspace", 31),
            ("MarkSeen", 32),
            ("ActivityOutput", 33),
            ("Consent", 34),
            ("SubscribeOverview", 35),
            ("Preview", 36),
            ("Reveal", 37),
            ("SetAttention", 38),
            ("WindowFocused", 39),
            ("ShowOverview", 40),
            ("DesktopServices", 41),
            ("Key", 42),
            ("Text", 43),
            ("FocusReport", 44),
            ("SelectRange", 45),
            ("Span", 46),
            ("Search", 47),
            ("SearchVisible", 48),
            ("ScrollTo", 49),
            ("ScrollToOffset", 50),
            ("MarkAllSeen", 51),
            ("PromotePane", 52),
            ("EndWorkspace", 53),
            ("RaiseWorkspace", 54),
            ("AnswerHeld", 55),
            ("MoveTerminalToNewWindow", 56),
            ("LinkAt", 57),
            ("Sync", 58),
            ("PasteRaw", 59),
            ("SetWittyMode", 60),
            ("CloseUnlessRunning", 61),
            ("OpenGit", 62),
            ("GitPage", 63),
            ("GitRead", 64),
            ("CreateWorkspaceIn", 65),
            ("MoveWorkspace", 66),
            ("GitAction", 67),
            ("RescanInstalled", 68),
            ("Hosting", 69),
            ("SwapPanes", 70),
            ("Broadcast", 71),
            ("OpenLayout", 72),
            ("ArrangePane", 73),
            ("ClipboardAnswer", 74),
            ("DesktopTheme", 75),
            ("ScrollToTop", 76),
            ("DropPaths", 77),
            ("QuickSelect", 78),
            ("SubscribeMessages", 79),
            ("SetPairStopped", 80),
            ("DiscardMessage", 81),
            ("SetTerminalMessages", 82),
            ("SetAgentMessages", 83),
        ],
        samples,
        labels: labels!(
            ClientMsg,
            [
                ClientMsg::Hello { .. } => "Hello",
                ClientMsg::Pace { .. } => "Pace",
                ClientMsg::FrameDone { .. } => "FrameDone",
                ClientMsg::Paste { .. } => "Paste",
                ClientMsg::Resize { .. } => "Resize",
                ClientMsg::Scroll { .. } => "Scroll",
                ClientMsg::ScrollToBottom { .. } => "ScrollToBottom",
                ClientMsg::Mouse { .. } => "Mouse",
                ClientMsg::NewTab { .. } => "NewTab",
                ClientMsg::Split { .. } => "Split",
                ClientMsg::CloseTerminal { .. } => "CloseTerminal",
                ClientMsg::CloseTab { .. } => "CloseTab",
                ClientMsg::Focus { .. } => "Focus",
                ClientMsg::SelectTab { .. } => "SelectTab",
                ClientMsg::MoveTab { .. } => "MoveTab",
                ClientMsg::RenameTab { .. } => "RenameTab",
                ClientMsg::ReopenClosed { .. } => "ReopenClosed",
                ClientMsg::QuitAll => "QuitAll",
                ClientMsg::Detach => "Detach",
                ClientMsg::SetRatio { .. } => "SetRatio",
                ClientMsg::Attach { .. } => "Attach",
                ClientMsg::MoveTabToNewWindow { .. } => "MoveTabToNewWindow",
                ClientMsg::DropTabOutside { .. } => "DropTabOutside",
                ClientMsg::ClaimDroppedTab { .. } => "ClaimDroppedTab",
                ClientMsg::ToggleScratch => "ToggleScratch",
                ClientMsg::PromoteScratch => "PromoteScratch",
                ClientMsg::Launch { .. } => "Launch",
                ClientMsg::SetPrefs(_) => "SetPrefs",
                ClientMsg::SwitchWorkspace { .. } => "SwitchWorkspace",
                ClientMsg::RenameWorkspace { .. } => "RenameWorkspace",
                ClientMsg::MoveTabToWorkspace { .. } => "MoveTabToWorkspace",
                ClientMsg::MoveTerminalToWorkspace { .. } => "MoveTerminalToWorkspace",
                ClientMsg::MarkSeen { .. } => "MarkSeen",
                ClientMsg::ActivityOutput { .. } => "ActivityOutput",
                ClientMsg::Consent { .. } => "Consent",
                ClientMsg::SubscribeOverview { .. } => "SubscribeOverview",
                ClientMsg::Preview { .. } => "Preview",
                ClientMsg::Reveal { .. } => "Reveal",
                ClientMsg::SetAttention { .. } => "SetAttention",
                ClientMsg::WindowFocused { .. } => "WindowFocused",
                ClientMsg::ShowOverview { .. } => "ShowOverview",
                ClientMsg::DesktopServices { .. } => "DesktopServices",
                ClientMsg::Key { .. } => "Key",
                ClientMsg::Text { .. } => "Text",
                ClientMsg::FocusReport { .. } => "FocusReport",
                ClientMsg::SelectRange { .. } => "SelectRange",
                ClientMsg::Span { .. } => "Span",
                ClientMsg::Search { .. } => "Search",
                ClientMsg::SearchVisible { .. } => "SearchVisible",
                ClientMsg::ScrollTo { .. } => "ScrollTo",
                ClientMsg::ScrollToOffset { .. } => "ScrollToOffset",
                ClientMsg::MarkAllSeen => "MarkAllSeen",
                ClientMsg::PromotePane { .. } => "PromotePane",
                ClientMsg::EndWorkspace { .. } => "EndWorkspace",
                ClientMsg::RaiseWorkspace { .. } => "RaiseWorkspace",
                ClientMsg::AnswerHeld { .. } => "AnswerHeld",
                ClientMsg::MoveTerminalToNewWindow { .. } => "MoveTerminalToNewWindow",
                ClientMsg::LinkAt { .. } => "LinkAt",
                ClientMsg::Sync { .. } => "Sync",
                ClientMsg::PasteRaw { .. } => "PasteRaw",
                ClientMsg::SetWittyMode { .. } => "SetWittyMode",
                ClientMsg::CloseUnlessRunning(_) => "CloseUnlessRunning",
                ClientMsg::OpenGit {..} => "OpenGit",
                ClientMsg::GitPage {..} => "GitPage",
                ClientMsg::GitRead {..} => "GitRead",
                ClientMsg::CreateWorkspaceIn {..} => "CreateWorkspaceIn",
                ClientMsg::MoveWorkspace {..} => "MoveWorkspace",
                ClientMsg::GitAction{..}=>"GitAction",
                ClientMsg::RescanInstalled => "RescanInstalled",
                ClientMsg::Hosting { .. } => "Hosting",
                ClientMsg::SwapPanes { .. } => "SwapPanes",
                ClientMsg::Broadcast { .. } => "Broadcast",
                ClientMsg::OpenLayout { .. } => "OpenLayout",
                ClientMsg::ArrangePane { .. } => "ArrangePane",
                ClientMsg::ClipboardAnswer { .. } => "ClipboardAnswer",
                ClientMsg::DesktopTheme { .. } => "DesktopTheme",
                ClientMsg::ScrollToTop { .. } => "ScrollToTop",
                ClientMsg::DropPaths { .. } => "DropPaths",
                ClientMsg::QuickSelect { .. } => "QuickSelect",
                ClientMsg::SubscribeMessages { .. } => "SubscribeMessages",
                ClientMsg::SetPairStopped { .. } => "SetPairStopped",
                ClientMsg::DiscardMessage { .. } => "DiscardMessage",
                ClientMsg::SetTerminalMessages { .. } => "SetTerminalMessages",
                ClientMsg::SetAgentMessages { .. } => "SetAgentMessages",
            ]
        ),
    }
}

/// A message between two agents, one of them gone, with every list filled.
fn agent_messages() -> ServerMsg {
    let party = |id, name, term| PartyView {
        id,
        name: witty_protocol::WireName::cut(name),
        agent: witty_protocol::WireName::cut("Codex"),
        term,
    };
    ServerMsg::AgentMessages {
        reset: true,
        messages: [AgentMessageView {
            id: 7,
            from: party(1, "Dashboards", Some(term(1))),
            to: party(2, "Price API", None),
            text: WireText::cut("rows first?"),
            at_unix_ms: 1_700_000_000_000,
            state: DeliveryView::Failed(UndeliveredView::Closed),
        }]
        .into(),
        dropped: [3].into(),
        pairs: [PairView {
            a: 1,
            b: 2,
            stopped: true,
            asking: Some(term(1)),
            without_user: Some(6),
        }]
        .into(),
        kinds: [KindView {
            adapter: WireText::cut("codex"),
            name: witty_protocol::WireName::cut("Codex"),
            on: true,
            change: Some(KindChangeView::TurningOff),
        }]
        .into(),
    }
}

wire_enum!(
    kind_change_view,
    KindChangeView,
    [
        ("TurningOn", 0, KindChangeView::TurningOn => KindChangeView::TurningOn),
        ("TurningOff", 1, KindChangeView::TurningOff => KindChangeView::TurningOff),
    ]
);

wire_enum!(
    delivery_view,
    DeliveryView,
    [
        ("NotSent", 0, DeliveryView::NotSent => DeliveryView::NotSent),
        ("Waiting", 1, DeliveryView::Waiting => DeliveryView::Waiting),
        ("Notified", 2, DeliveryView::Notified => DeliveryView::Notified),
        ("Read", 3, DeliveryView::Read => DeliveryView::Read),
        (
            "Failed",
            4,
            DeliveryView::Failed(_) => DeliveryView::Failed(UndeliveredView::Discarded)
        ),
    ]
);

wire_enum!(
    undelivered_view,
    UndeliveredView,
    [
        ("Closed", 0, UndeliveredView::Closed => UndeliveredView::Closed),
        (
            "SessionChanged",
            1,
            UndeliveredView::SessionChanged => UndeliveredView::SessionChanged
        ),
        ("Discarded", 2, UndeliveredView::Discarded => UndeliveredView::Discarded),
        ("NotAllowed", 3, UndeliveredView::NotAllowed => UndeliveredView::NotAllowed),
        (
            "NotWoken",
            4,
            UndeliveredView::NotWoken { .. } => UndeliveredView::NotWoken {
                why: witty_protocol::WireName::cut("no such thread"),
            }
        ),
        ("AgentExited", 5, UndeliveredView::AgentExited => UndeliveredView::AgentExited),
        ("Unanswered", 6, UndeliveredView::Unanswered => UndeliveredView::Unanswered),
    ]
);

wire_enum!(
    messages_state_view,
    MessagesStateView,
    [
        ("Off", 0, MessagesStateView::Off => MessagesStateView::Off),
        ("On", 1, MessagesStateView::On => MessagesStateView::On),
        ("TurnedOff", 2, MessagesStateView::TurnedOff => MessagesStateView::TurnedOff),
        (
            "NeedsRestart",
            3,
            MessagesStateView::NeedsRestart { .. } => MessagesStateView::NeedsRestart {
                command: WireText::cut("codex resume u-1"),
                other_tab: true,
            }
        ),
        (
            "NotYet",
            4,
            MessagesStateView::NotYet { .. } => MessagesStateView::NotYet {
                why: WireText::cut("no session yet"),
            }
        ),
    ]
);

/// `ServerMsg`: every server message.
#[allow(clippy::too_many_lines)]
pub fn server_msg() -> WireEnum<ServerMsg> {
    let m = |name, msg| (name, msg);
    let mut summary = WorkspaceSummary::default();
    summary.id = workspace_id(7);
    summary.name = witty_protocol::WireName::cut("witty");
    summary.shown = true;
    summary.repo = Some(witty_protocol::WirePath::new("/r/.git").expect("fits"));
    summary.directory = witty_protocol::WirePath::new("/r");
    summary.tabs = 2;
    summary.has_git = true;
    summary.needs_you = 3;
    let mut session = SessionView::default();
    session.id = SessionId::from(5);
    session.title = witty_protocol::WireName::cut("vim");
    session.cwd = Some(witty_protocol::WirePath::new("/tmp").expect("fits"));
    session.last_command = Some(witty_protocol::WireText::cut("cargo test"));
    session.profile = Some(witty_protocol::WireName::cut("Claude Code here"));
    let mut consent = ConsentView::default();
    consent.adapter = witty_protocol::WireText::cut("claude-code");
    consent.agent_name = witty_protocol::WireName::cut("Claude Code");
    consent.path = witty_protocol::WireText::cut("/home/u/.claude/settings.json");
    consent.addition = witty_protocol::WireText::cut("{}");
    consent.file_exists = true;
    consent.summary = witty_protocol::WireText::cut("Witty can add hooks.");
    consent.kind = ConsentKindView::Messages {
        question: 7,
        command: witty_protocol::WireText::cut("claude mcp add witty"),
    };
    let mut unset = term_update();
    unset.cursor.shape = CursorShape::Unset;
    // Row starts unchanged since the session's last update of the terminal.
    let mut unchanged = term_update();
    unchanged.full = false;
    unchanged.row_starts = None;
    unchanged.failed_rows = None;
    let samples = vec![
        m(
            "Welcome",
            ServerMsg::Welcome {
                proto: 1,
                server_version: "0.1.0".into(),
            },
        ),
        m(
            "Incompatible",
            ServerMsg::Incompatible {
                server_proto: 2,
                server_version: "0.2.0".into(),
            },
        ),
        m("Workspace", ServerMsg::Workspace(workspace_view())),
        m("TermUpdate", ServerMsg::TermUpdate(term_update())),
        m("TermUpdate", ServerMsg::TermUpdate(unset)),
        m("TermUpdate", ServerMsg::TermUpdate(unchanged)),
        m(
            "SelectedText",
            ServerMsg::SelectedText {
                text: witty_protocol::WireText::cut("sel"),
            },
        ),
        m(
            "ClosedSessions",
            ServerMsg::ClosedSessions([session].into()),
        ),
        m(
            "ForegroundBusy",
            ServerMsg::ForegroundBusy {
                term: term(1),
                busy: true,
            },
        ),
        m(
            "Notice",
            ServerMsg::Notice {
                text: witty_protocol::WireText::cut("hi"),
            },
        ),
        m("WindowClosed", ServerMsg::WindowClosed),
        m(
            "OpenWindow",
            ServerMsg::OpenWindow {
                workspace: workspace_id(7),
            },
        ),
        m("TabDropOffered", ServerMsg::TabDropOffered { tab: tab(4) }),
        m("Workspaces", ServerMsg::Workspaces([summary].into())),
        m(
            "RepoOffer",
            ServerMsg::RepoOffer {
                term: term(5),
                repo: witty_protocol::WirePath::new("/r/.git").expect("fits"),
                repo_name: witty_protocol::WireName::cut("r"),
            },
        ),
        m(
            "Activity",
            ServerMsg::Activity {
                term: term(2),
                reset: true,
                entries: [
                    activity_entry(1, EntryStateView::Running),
                    activity_entry(2, EntryStateView::Passed),
                    activity_entry(3, EntryStateView::Failed { exit: Some(-1) }),
                    activity_entry(4, EntryStateView::Failed { exit: None }),
                    activity_entry(5, EntryStateView::Interrupted),
                ]
                .into(),
            },
        ),
        m(
            "ActivityOutput",
            ServerMsg::ActivityOutput {
                term: term(2),
                entry: 3,
                text: witty_protocol::WireText::cut("out"),
                truncated: true,
            },
        ),
        m("ConsentRequest", ServerMsg::ConsentRequest(consent)),
        m(
            "TerminalNotification",
            ServerMsg::TerminalNotification(notification()),
        ),
        m("Overview", ServerMsg::Overview(overview_view())),
        m("Overview", ServerMsg::Overview(OverviewView::default())),
        m(
            "Raise",
            ServerMsg::Raise {
                activation_token: Some(
                    witty_protocol::WireToken::try_new("tok").expect("a valid token"),
                ),
            },
        ),
        m(
            "Raise",
            ServerMsg::Raise {
                activation_token: None,
            },
        ),
        m(
            "OpenOverview",
            ServerMsg::OpenOverview {
                request: OverviewRequest::ConfirmQuitAll,
            },
        ),
        m(
            "OverviewRequest",
            ServerMsg::OverviewRequest(OverviewRequest::Show),
        ),
        m(
            "Span",
            ServerMsg::Span {
                term: term(1),
                request: 2,
                range: Some(PosRange::new(at(4, 3), at(4, 7))),
            },
        ),
        m(
            "Span",
            ServerMsg::Span {
                term: term(1),
                request: 2,
                range: None,
            },
        ),
        m(
            "SearchResult",
            ServerMsg::SearchResult {
                term: term(1),
                request: 3,
                outcome: SearchOutcome::BadPattern(witty_protocol::WireText::cut("unclosed group")),
            },
        ),
        m("NeedsYou", ServerMsg::NeedsYou { count: 3 }),
        m(
            "SearchMatches",
            ServerMsg::SearchMatches {
                term: term(1),
                request: 4,
                matches: [PosRange::new(at(4, 3), at(4, 5))].into(),
            },
        ),
        m("HandedOff", ServerMsg::HandedOff),
        m(
            "Link",
            ServerMsg::Link {
                term: term(1),
                request: 9,
                link: Some(LinkView::new(
                    vec![range(), range()],
                    LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example")),
                )),
            },
        ),
        m(
            "Link",
            ServerMsg::Link {
                term: term(1),
                request: 10,
                link: None,
            },
        ),
        m("Synced", ServerMsg::Synced { id: 300 }),
        m("Upgrading", ServerMsg::Upgrading),
        m(
            "Relaunch",
            ServerMsg::Relaunch {
                exe: witty_protocol::WirePath::new("/j").expect("short"),
                args: [
                    witty_protocol::WireText::cut("--attach-workspace"),
                    witty_protocol::WireText::cut("7"),
                ]
                .into(),
            },
        ),
        m(
            "UpgradeAborted",
            ServerMsg::UpgradeAborted {
                text: witty_protocol::WireText::cut("no"),
            },
        ),
        m(
            "Installed",
            ServerMsg::Installed {
                agents: [witty_protocol::InstalledAgent {
                    id: WireText::cut("codex"),
                    name: witty_protocol::WireName::cut("Codex"),
                    command: [WireText::cut("codex")].into(),
                }]
                .into(),
                shells: [witty_protocol::InstalledShell {
                    name: witty_protocol::WireName::cut("zsh"),
                    display: witty_protocol::WireName::cut("Zsh"),
                    path: witty_protocol::WirePath::new("/bin/zsh").expect("fits"),
                }]
                .into(),
            },
        ),
        m("WittyMode", ServerMsg::WittyMode { on: true }),
        m("Exiting", ServerMsg::Exiting),
        m(
            "CloseAsks",
            ServerMsg::CloseAsks {
                target: CloseTarget::Tabs([tab(4), tab(5)].into()),
                own: true,
                scratch: true,
            },
        ),
        m(
            "GitEvent",
            ServerMsg::GitEvent {
                workspace: workspace_id(2),
                tab: tab(1),
                request: 4,
                operation: 3,
                event: Box::new(witty_protocol::write::Event::Progress(WireText::cut(
                    "checking",
                ))),
            },
        ),
        m(
            "GitExpired",
            ServerMsg::GitExpired {
                workspace: workspace_id(2),
                tab: tab(1),
                generation: 7,
            },
        ),
        m(
            "GitChanged",
            ServerMsg::GitChanged {
                workspace: workspace_id(2),
                tab: tab(1),
                generation: 7,
            },
        ),
        m(
            "GitResult",
            ServerMsg::GitResult {
                workspace: workspace_id(2),
                tab: tab(1),
                request: 1,
                answer: GitAnswer::Preview {
                    text: WireText::cut("diff"),
                    truncated: true,
                },
            },
        ),
        m(
            "Placed",
            ServerMsg::Placed {
                workspace: workspace_id(2),
                name: witty_protocol::WireName::cut("work"),
                what: PlacedView::Opened,
                elsewhere: true,
            },
        ),
        m(
            "LayoutPanels",
            ServerMsg::LayoutPanels {
                workspace: workspace_id(2),
                choices: [(term(3), true)].into(),
            },
        ),
        (
            "QuickMatches",
            ServerMsg::QuickMatches {
                term: term(1),
                request: 1,
                matches: [witty_protocol::QuickMatchView {
                    range: PosRange::new(at(4, 3), at(4, 4)),
                    link: true,
                }]
                .into(),
            },
        ),
        m(
            "HostingResult",
            ServerMsg::HostingResult {
                workspace: workspace_id(2),
                tab: tab(1),
                request: 1,
                answer: Box::new(witty_protocol::hosting::HostingAnswer::DeleteCancelled),
            },
        ),
        m(
            "ClipboardQuestion",
            ServerMsg::ClipboardQuestion {
                term: term(1),
                request: 3,
                bytes: 2,
            },
        ),
        m(
            "ClipboardWrite",
            ServerMsg::ClipboardWrite {
                term: term(1),
                request: Some(3),
                text: WireText::cut("hi"),
            },
        ),
        ("AgentMessages", agent_messages()),
        (
            "ConsentWithdrawn",
            ServerMsg::ConsentWithdrawn {
                adapter: witty_protocol::WireText::cut("claude-code"),
                about: ConsentAbout::Activity,
            },
        ),
    ];
    WireEnum {
        name: "ServerMsg",
        pins: &[
            ("Welcome", 0),
            ("Incompatible", 1),
            ("Workspace", 2),
            ("TermUpdate", 3),
            ("SelectedText", 4),
            ("ClosedSessions", 5),
            ("ForegroundBusy", 6),
            ("Notice", 7),
            ("WindowClosed", 8),
            ("OpenWindow", 9),
            ("TabDropOffered", 10),
            ("Workspaces", 11),
            ("RepoOffer", 12),
            ("Activity", 13),
            ("ActivityOutput", 14),
            ("ConsentRequest", 15),
            ("TerminalNotification", 16),
            ("Overview", 17),
            ("Raise", 18),
            ("OpenOverview", 19),
            ("OverviewRequest", 20),
            ("Span", 21),
            ("SearchResult", 22),
            ("NeedsYou", 23),
            ("SearchMatches", 24),
            ("HandedOff", 25),
            ("Link", 26),
            ("Synced", 27),
            ("Upgrading", 28),
            ("Relaunch", 29),
            ("UpgradeAborted", 30),
            ("WittyMode", 31),
            ("Exiting", 32),
            ("CloseAsks", 33),
            ("Placed", 34),
            ("GitResult", 35),
            ("GitEvent", 36),
            ("GitChanged", 37),
            ("GitExpired", 38),
            ("Installed", 39),
            ("HostingResult", 40),
            ("LayoutPanels", 41),
            ("ClipboardQuestion", 42),
            ("ClipboardWrite", 43),
            ("QuickMatches", 44),
            ("AgentMessages", 45),
            ("ConsentWithdrawn", 46),
        ],
        samples,
        labels: labels!(
            ServerMsg,
            [
                ServerMsg::Welcome { .. } => "Welcome",
                ServerMsg::Incompatible { .. } => "Incompatible",
                ServerMsg::Workspace(_) => "Workspace",
                ServerMsg::TermUpdate(_) => "TermUpdate",
                ServerMsg::SelectedText { .. } => "SelectedText",
                ServerMsg::ClosedSessions(_) => "ClosedSessions",
                ServerMsg::ForegroundBusy { .. } => "ForegroundBusy",
                ServerMsg::Notice { .. } => "Notice",
                ServerMsg::WindowClosed => "WindowClosed",
                ServerMsg::OpenWindow { .. } => "OpenWindow",
                ServerMsg::TabDropOffered { .. } => "TabDropOffered",
                ServerMsg::Workspaces(_) => "Workspaces",
                ServerMsg::RepoOffer { .. } => "RepoOffer",
                ServerMsg::Activity { .. } => "Activity",
                ServerMsg::ActivityOutput { .. } => "ActivityOutput",
                ServerMsg::ConsentRequest(_) => "ConsentRequest",
                ServerMsg::TerminalNotification(_) => "TerminalNotification",
                ServerMsg::Overview(_) => "Overview",
                ServerMsg::Raise { .. } => "Raise",
                ServerMsg::OpenOverview { .. } => "OpenOverview",
                ServerMsg::OverviewRequest(_) => "OverviewRequest",
                ServerMsg::Span { .. } => "Span",
                ServerMsg::SearchResult { .. } => "SearchResult",
                ServerMsg::NeedsYou { .. } => "NeedsYou",
                ServerMsg::SearchMatches { .. } => "SearchMatches",
                ServerMsg::HandedOff => "HandedOff",
                ServerMsg::Link { .. } => "Link",
                ServerMsg::Synced { .. } => "Synced",
                ServerMsg::Upgrading => "Upgrading",
                ServerMsg::Relaunch { .. } => "Relaunch",
                ServerMsg::UpgradeAborted { .. } => "UpgradeAborted",
                ServerMsg::WittyMode { .. } => "WittyMode",
                ServerMsg::Exiting => "Exiting",
                ServerMsg::CloseAsks { .. } => "CloseAsks",
                ServerMsg::Placed { .. } => "Placed",
                ServerMsg::GitResult { .. } => "GitResult",
                ServerMsg::GitEvent {..} => "GitEvent",
                ServerMsg::GitChanged {..} => "GitChanged",
                ServerMsg::GitExpired {..} => "GitExpired",
                ServerMsg::Installed {..} => "Installed",
                ServerMsg::HostingResult { .. } => "HostingResult",
                ServerMsg::LayoutPanels { .. } => "LayoutPanels",
                ServerMsg::ClipboardQuestion { .. } => "ClipboardQuestion",
                ServerMsg::ClipboardWrite { .. } => "ClipboardWrite",
                ServerMsg::QuickMatches { .. } => "QuickMatches",
                ServerMsg::AgentMessages { .. } => "AgentMessages",
                ServerMsg::ConsentWithdrawn { .. } => "ConsentWithdrawn",
            ]
        ),
    }
}

wire_enum!(
    split_dir,
    SplitDir,
    [
        ("Right", 0, SplitDir::Right => SplitDir::Right),
        ("Down", 1, SplitDir::Down => SplitDir::Down),
    ]
);

wire_enum!(
    mouse_mode,
    MouseMode,
    [
        ("Off", 0, MouseMode::Off => MouseMode::Off),
        ("Click", 1, MouseMode::Click => MouseMode::Click),
        ("Drag", 2, MouseMode::Drag => MouseMode::Drag),
        ("Motion", 3, MouseMode::Motion => MouseMode::Motion),
    ]
);

wire_enum!(
    cursor_shape,
    CursorShape,
    [
        ("Block", 0, CursorShape::Block => CursorShape::Block),
        ("Beam", 1, CursorShape::Beam => CursorShape::Beam),
        ("Underline", 2, CursorShape::Underline => CursorShape::Underline),
        ("Unset", 3, CursorShape::Unset => CursorShape::Unset),
    ]
);

wire_enum!(
    mouse_kind,
    MouseKind,
    [
        ("Press", 0, MouseKind::Press => MouseKind::Press),
        ("Release", 1, MouseKind::Release => MouseKind::Release),
        ("Move", 2, MouseKind::Move => MouseKind::Move),
        ("WheelUp", 3, MouseKind::WheelUp => MouseKind::WheelUp),
        ("WheelDown", 4, MouseKind::WheelDown => MouseKind::WheelDown),
    ]
);

wire_enum!(
    layout_node,
    LayoutNode,
    [
        ("Leaf", 0, LayoutNode::Leaf(..) => LayoutNode::Leaf(term(1))),
        (
            "Split",
            1,
            LayoutNode::Split { .. } => LayoutNode::Split {
                dir: SplitDir::Down,
                ratio: 0.5
            }
        ),
    ]
);

wire_enum!(
    branch_view,
    BranchView,
    [
        ("Unknown", 0, BranchView::Unknown => BranchView::Unknown),
        ("Named", 1, BranchView::Named(..) => BranchView::Named(witty_protocol::WireName::cut("main"))),
        ("Detached", 2, BranchView::Detached(..) => BranchView::Detached(witty_protocol::WireName::cut("abc1234"))),
    ]
);

wire_enum!(
    window_mode_view,
    WindowModeView,
    [
        ("Window", 0, WindowModeView::Window => WindowModeView::Window),
        ("Switcher", 1, WindowModeView::Switcher => WindowModeView::Switcher),
        ("Single", 2, WindowModeView::Single => WindowModeView::Single),
    ]
);

wire_enum!(
    workspace_target,
    WorkspaceTarget,
    [
        ("Existing", 0, WorkspaceTarget::Existing(..) => WorkspaceTarget::Existing(workspace_id(2))),
        ("New", 1, WorkspaceTarget::New => WorkspaceTarget::New),
        ("Repo", 2, WorkspaceTarget::Repo => WorkspaceTarget::Repo),
    ]
);

wire_enum!(
    git_open,
    GitOpen,
    [
        ("Terminal", 0, GitOpen::Terminal(..) => GitOpen::Terminal(term(2))),
        ("Folder", 1, GitOpen::Folder(..) => GitOpen::Folder(witty_protocol::WirePath::new("/r").expect("fits"))),
        ("Picker", 2, GitOpen::Picker => GitOpen::Picker),
        ("Worktree", 3, GitOpen::Worktree { .. } => GitOpen::Worktree {
            tab: tab(4), path: witty_protocol::WirePath::new("/r").expect("fits")
        }),
        ("Browser", 4, GitOpen::Browser(..) => GitOpen::Browser(Some(term(2)))),
        ("BrowserFolder", 5, GitOpen::BrowserFolder(..) => GitOpen::BrowserFolder(witty_protocol::WirePath::new("/r").expect("fits"))),
    ]
);

wire_enum!(
    git_query,
    GitQuery,
    [
        ("Approve", 0, GitQuery::Approve(..) => GitQuery::Approve(witty_protocol::WirePath::new("/r").expect("fits"))),
        ("Refresh", 1, GitQuery::Refresh => GitQuery::Refresh),
        ("File", 2, GitQuery::File { .. } => GitQuery::File { row: 2, staged: false }),
        ("Commit", 3, GitQuery::Commit(..) => GitQuery::Commit(1)),
        ("Reference", 4, GitQuery::Reference(..) => GitQuery::Reference(2)),
        ("History",5,GitQuery::History(..)=>GitQuery::History(Box::new(witty_protocol::review::history::Request::first()))),
        ("CheckWalk",6, GitQuery::CheckWalk=>GitQuery::CheckWalk),
        ("Explore",7,GitQuery::Explore(..)=>GitQuery::Explore(Box::new(witty_protocol::review::explore::Request::tree(WireText::cut("a"),None)))),
        ("Compare",8,GitQuery::Compare(..)=>GitQuery::Compare(Box::default())),
        ("Working",9,GitQuery::Working{..}=>GitQuery::Working{row:0,staged:true,options:witty_protocol::review::Options::default()}),
        ("Editor",10,GitQuery::Editor(..)=>GitQuery::Editor(witty_protocol::review::PathKey{request:8,index:4})),
        ("Recall",11,GitQuery::Recall=>GitQuery::Recall),
        ("Forget",12,GitQuery::Forget=>GitQuery::Forget),
    ]
);

wire_enum!(
    git_ref_kind,
    GitRefKind,
    [
        ("Branch", 0, GitRefKind::Branch => GitRefKind::Branch),
        ("Remote", 1, GitRefKind::Remote => GitRefKind::Remote),
        ("RemoteBranch", 2, GitRefKind::RemoteBranch => GitRefKind::RemoteBranch),
        ("Tag", 3, GitRefKind::Tag => GitRefKind::Tag),
        ("Stash", 4, GitRefKind::Stash => GitRefKind::Stash),
    ]
);

wire_enum!(
    git_answer,
    GitAnswer,
    [
        ("Snapshot", 0, GitAnswer::Snapshot(..) => GitAnswer::Snapshot(Box::new(witty_protocol::GitSnapshot {
            remote_heads: [(WireText::cut("r"), WireText::cut("b"))].into(),
            ..Default::default()
        }))),
        ("Preview", 1, GitAnswer::Preview { .. } => GitAnswer::Preview { text: WireText::cut("diff"), truncated: false }),
        ("Error", 2, GitAnswer::Error { .. } => GitAnswer::Error { message: WireText::cut("Offline"), reconnect: true }),
        ("History",3,GitAnswer::History(..)=>GitAnswer::History(Box::default())),
        ("Explore",4,GitAnswer::Explore(..)=>GitAnswer::Explore(Box::new(witty_protocol::review::explore::Page::Tree(witty_protocol::review::explore::Tree::default())))),
        ("Moved",5, GitAnswer::Moved(..)=>GitAnswer::Moved(true)),
        ("Editor",6,GitAnswer::Editor(..)=>GitAnswer::Editor(witty_protocol::WirePath::new("/r/a").expect("path"))),
        ("Expanded",7,GitAnswer::Expanded{..}=>GitAnswer::Expanded{text:WireText::cut("preview"), truncated:true}),
        ("Approval",8,GitAnswer::Approval(..)=>GitAnswer::Approval(witty_protocol::WireVec::default())),
    ]
);

wire_enum!(
    git_page,
    GitPageView,
    [
        ("Auto", 0, GitPageView::Auto => GitPageView::Auto),
        ("Changes", 1, GitPageView::Changes => GitPageView::Changes),
        ("History", 2, GitPageView::History => GitPageView::History),
        ("Browser", 3, GitPageView::Browser => GitPageView::Browser),
    ]
);

wire_enum!(
    tab_content,
    TabContentView,
    [
        ("Terminals", 0, TabContentView::Terminals {..} => TabContentView::Terminals {layout:LayoutView::default(),focused:term(1)}),
        ("Git", 1, TabContentView::Git {..} => TabContentView::Git {folder:None,source:None,page:GitPageView::Auto}),
    ]
);

wire_enum!(
    close_target,
    CloseTarget,
    [
        ("Terminal", 0, CloseTarget::Terminal(..) => CloseTarget::Terminal(term(1))),
        ("Tabs", 1, CloseTarget::Tabs(..) => CloseTarget::Tabs([tab(4), tab(5)].into())),
    ]
);

wire_enum!(
    placed_view,
    PlacedView,
    [
        ("Moved", 0, PlacedView::Moved => PlacedView::Moved),
        ("Opened", 1, PlacedView::Opened => PlacedView::Opened),
    ]
);

wire_enum!(
    progress_view,
    ProgressView,
    [
        ("Running", 0, ProgressView::Running(..) => ProgressView::Running(Some(100))),
        ("Paused", 1, ProgressView::Paused(..) => ProgressView::Paused(Some(0))),
        ("Error", 2, ProgressView::Error(..) => ProgressView::Error(None)),
    ]
);

wire_enum!(
    status_view,
    StatusView,
    [
        ("Idle", 0, StatusView::Idle => StatusView::Idle),
        ("NewOutput", 1, StatusView::NewOutput => StatusView::NewOutput),
        ("Working", 2, StatusView::Working => StatusView::Working),
        ("GoneQuiet", 3, StatusView::GoneQuiet => StatusView::GoneQuiet),
        ("Done", 4, StatusView::Done => StatusView::Done),
        ("Failed", 5, StatusView::Failed => StatusView::Failed),
        ("NeedsYou", 6, StatusView::NeedsYou => StatusView::NeedsYou),
    ]
);

wire_enum!(
    entry_state_view,
    EntryStateView,
    [
        ("Running", 0, EntryStateView::Running => EntryStateView::Running),
        ("Passed", 1, EntryStateView::Passed => EntryStateView::Passed),
        ("Failed", 2, EntryStateView::Failed { .. } => EntryStateView::Failed { exit: Some(-1) }),
        ("Interrupted", 3, EntryStateView::Interrupted => EntryStateView::Interrupted),
    ]
);

wire_enum!(
    consent_choice,
    ConsentChoice,
    [
        ("Add", 0, ConsentChoice::Add => ConsentChoice::Add),
        ("NotNow", 1, ConsentChoice::NotNow => ConsentChoice::NotNow),
        ("Never", 2, ConsentChoice::Never => ConsentChoice::Never),
    ]
);

wire_enum!(
    consent_kind_view,
    ConsentKindView,
    [
        ("Activity", 0, ConsentKindView::Activity => ConsentKindView::Activity),
        ("Messages", 1, ConsentKindView::Messages { .. } => ConsentKindView::Messages {
            question: 7,
            command: witty_protocol::WireText::cut("claude mcp add witty"),
        }),
    ]
);

wire_enum!(
    consent_about,
    ConsentAbout,
    [
        ("Activity", 0, ConsentAbout::Activity => ConsentAbout::Activity),
        ("Messages", 1, ConsentAbout::Messages { .. } => ConsentAbout::Messages { question: 7 }),
    ]
);

wire_enum!(
    notify_source_view,
    NotifySourceView,
    [
        ("Osc9", 0, NotifySourceView::Osc9 => NotifySourceView::Osc9),
        ("Osc99", 1, NotifySourceView::Osc99 => NotifySourceView::Osc99),
        ("Osc777", 2, NotifySourceView::Osc777 => NotifySourceView::Osc777),
    ]
);

wire_enum!(
    urgency_view,
    UrgencyView,
    [
        ("Low", 0, UrgencyView::Low => UrgencyView::Low),
        ("Normal", 1, UrgencyView::Normal => UrgencyView::Normal),
        ("Critical", 2, UrgencyView::Critical => UrgencyView::Critical),
    ]
);

wire_enum!(
    occasion_view,
    OccasionView,
    [
        ("Always", 0, OccasionView::Always => OccasionView::Always),
        ("Unfocused", 1, OccasionView::Unfocused => OccasionView::Unfocused),
        ("Invisible", 2, OccasionView::Invisible => OccasionView::Invisible),
    ]
);

/// `AttachTo`; `Handoff` carries a `HandoffRequest`, an enum two levels down.
pub fn attach_to() -> WireEnum<AttachTo> {
    let handoff = |request| AttachTo::Handoff {
        request,
        activation_token: Some(witty_protocol::WireToken::try_new("tok").expect("a valid token")),
    };
    WireEnum {
        name: "AttachTo",
        pins: &[
            ("Default", 0),
            ("Workspace", 1),
            ("NewWorkspace", 2),
            ("Overview", 3),
            ("Tray", 4),
            ("Handoff", 5),
            ("Profiles", 6),
        ],
        samples: vec![
            ("Default", AttachTo::Default),
            ("Workspace", AttachTo::Workspace(workspace_id(7))),
            (
                "NewWorkspace",
                AttachTo::NewWorkspace {
                    cwd_from: None,
                    name: None,
                },
            ),
            (
                "NewWorkspace",
                AttachTo::NewWorkspace {
                    cwd_from: Some(term(3)),
                    name: Some(witty_protocol::WireName::cut("release prep")),
                },
            ),
            ("Overview", AttachTo::Overview),
            ("Profiles", AttachTo::Profiles),
            ("Tray", AttachTo::Tray { launch_token: None }),
            ("Handoff", handoff(HandoffRequest::Raise)),
            (
                "Handoff",
                handoff(HandoffRequest::NewWorkspace {
                    cwd_from: Some(term(4)),
                }),
            ),
            (
                "Handoff",
                handoff(HandoffRequest::Workspace(workspace_id(7))),
            ),
            (
                "Handoff",
                AttachTo::Handoff {
                    request: HandoffRequest::NewWorkspace { cwd_from: None },
                    activation_token: None,
                },
            ),
        ],
        labels: labels!(
            AttachTo,
            [
                AttachTo::Default => "Default",
                AttachTo::Workspace(_) => "Workspace",
                AttachTo::NewWorkspace { .. } => "NewWorkspace",
                AttachTo::Overview => "Overview",
                AttachTo::Tray { .. } => "Tray",
                AttachTo::Handoff { .. } => "Handoff",
                AttachTo::Profiles => "Profiles",
            ]
        ),
    }
}

wire_enum!(
    handoff_request,
    HandoffRequest,
    [
        ("Raise", 0, HandoffRequest::Raise => HandoffRequest::Raise),
        (
            "NewWorkspace",
            1,
            HandoffRequest::NewWorkspace { .. } => HandoffRequest::NewWorkspace {
                cwd_from: Some(term(4))
            }
        ),
        ("Workspace", 2, HandoffRequest::Workspace(..) => HandoffRequest::Workspace(workspace_id(7))),
    ]
);

wire_enum!(
    overview_request,
    OverviewRequest,
    [
        ("Show", 0, OverviewRequest::Show => OverviewRequest::Show),
        ("ConfirmQuitAll", 1, OverviewRequest::ConfirmQuitAll => OverviewRequest::ConfirmQuitAll),
    ]
);

wire_enum!(
    attention_view,
    AttentionView,
    [
        ("Normal", 0, AttentionView::Normal => AttentionView::Normal),
        ("Muted", 1, AttentionView::Muted => AttentionView::Muted),
        ("Watched", 2, AttentionView::Watched => AttentionView::Watched),
    ]
);

wire_enum!(
    launch_cwd,
    LaunchCwd,
    [
        ("Default", 0, LaunchCwd::Default => LaunchCwd::Default),
        ("FromTerminal", 1, LaunchCwd::FromTerminal(..) => LaunchCwd::FromTerminal(term(3))),
        ("Path", 2, LaunchCwd::Path(..) => LaunchCwd::Path(witty_protocol::WirePath::new("/tmp").expect("within the cap"))),
    ]
);

wire_enum!(
    launch_place,
    LaunchPlace,
    [
        ("NewTab", 0, LaunchPlace::NewTab => LaunchPlace::NewTab),
        (
            "Split",
            1,
            LaunchPlace::Split { .. } => LaunchPlace::Split {
                term: term(2),
                dir: SplitDir::Down
            }
        ),
    ]
);

wire_enum!(
    color,
    Color,
    [
        ("Default", 0, Color::Default => Color::Default),
        ("Indexed", 1, Color::Indexed(..) => Color::Indexed(4)),
        ("Rgb", 2, Color::Rgb(..) => Color::Rgb(1, 2, 3)),
    ]
);

wire_enum!(
    screen_view,
    ScreenView,
    [
        ("Primary", 0, ScreenView::Primary => ScreenView::Primary),
        ("Alternate", 1, ScreenView::Alternate => ScreenView::Alternate),
    ]
);

wire_enum!(
    span_kind,
    SpanKind,
    [
        ("Word", 0, SpanKind::Word => SpanKind::Word),
        ("Line", 1, SpanKind::Line => SpanKind::Line),
        ("PreviousPrompt", 2, SpanKind::PreviousPrompt => SpanKind::PreviousPrompt),
        ("NextPrompt", 3, SpanKind::NextPrompt => SpanKind::NextPrompt),
        ("CommandPrompt", 4, SpanKind::CommandPrompt => SpanKind::CommandPrompt),
        ("CommandOutput", 5, SpanKind::CommandOutput => SpanKind::CommandOutput),
        ("LastCommandOutput", 6, SpanKind::LastCommandOutput => SpanKind::LastCommandOutput),
        ("PreviousFailed", 7, SpanKind::PreviousFailed => SpanKind::PreviousFailed),
    ]
);

wire_enum!(
    pattern_kind,
    PatternKind,
    [
        ("Literal", 0, PatternKind::Literal => PatternKind::Literal),
        ("Regex", 1, PatternKind::Regex => PatternKind::Regex),
    ]
);

wire_enum!(
    case_mode,
    CaseMode,
    [
        ("Sensitive", 0, CaseMode::Sensitive => CaseMode::Sensitive),
        ("Insensitive", 1, CaseMode::Insensitive => CaseMode::Insensitive),
        ("Smart", 2, CaseMode::Smart => CaseMode::Smart),
    ]
);

wire_enum!(
    direction,
    Direction,
    [
        ("Forward", 0, Direction::Forward => Direction::Forward),
        ("Backward", 1, Direction::Backward => Direction::Backward),
    ]
);

wire_enum!(
    search_from,
    SearchFrom,
    [
        ("At", 0, SearchFrom::At(..) => SearchFrom::At(at(4, 3))),
        ("Edge", 1, SearchFrom::Edge(..) => SearchFrom::Edge(ScreenView::Alternate)),
    ]
);

wire_enum!(
    search_outcome,
    SearchOutcome,
    [
        ("Found", 0, SearchOutcome::Found(..) => SearchOutcome::Found(range())),
        ("NotFound", 1, SearchOutcome::NotFound => SearchOutcome::NotFound),
        ("Gone", 2, SearchOutcome::Gone => SearchOutcome::Gone),
        (
            "BadPattern",
            3,
            SearchOutcome::BadPattern(..) => SearchOutcome::BadPattern(witty_protocol::WireText::cut("unclosed group"))
        ),
    ]
);

wire_enum!(
    link_target_view,
    LinkTargetView,
    [
        ("Url", 0, LinkTargetView::Url(..) => LinkTargetView::Url(witty_protocol::WireText::cut("https://a.example"))),
        (
            "File",
            1,
            LinkTargetView::File { .. } => LinkTargetView::File {
                path: witty_protocol::WireText::cut("/src/x.rs"),
                line: Some(3),
                col: None,
            }
        ),
        (
            "RefusedScheme",
            2,
            LinkTargetView::RefusedScheme(..) => LinkTargetView::RefusedScheme(witty_protocol::WireText::cut("ssh"))
        ),
        (
            "RefusedHost",
            3,
            LinkTargetView::RefusedHost(..) => LinkTargetView::RefusedHost(witty_protocol::WireText::cut("elsewhere"))
        ),
    ]
);

wire_enum!(
    key_kind,
    KeyKind,
    [
        ("Press", 0, KeyKind::Press => KeyKind::Press),
        ("Repeat", 1, KeyKind::Repeat => KeyKind::Repeat),
        ("Release", 2, KeyKind::Release => KeyKind::Release),
    ]
);

/// `KeyCode`; `Named` carries a `KeyName`.
pub fn key_code() -> WireEnum<KeyCode> {
    WireEnum {
        name: "KeyCode",
        pins: &[("Char", 0), ("Named", 1)],
        samples: vec![
            ("Char", KeyCode::Char('é')),
            ("Named", KeyCode::Named(KeyName::Escape)),
        ],
        labels: labels!(
            KeyCode,
            [KeyCode::Char(_) => "Char", KeyCode::Named(_) => "Named"]
        ),
    }
}

/// `KeyName`: every named key, and `F` last.
#[allow(clippy::too_many_lines)]
pub fn key_name() -> WireEnum<KeyName> {
    WireEnum {
        name: "KeyName",
        pins: &[
            ("Escape", 0),
            ("Enter", 1),
            ("Tab", 2),
            ("Backspace", 3),
            ("Insert", 4),
            ("Delete", 5),
            ("Left", 6),
            ("Right", 7),
            ("Up", 8),
            ("Down", 9),
            ("PageUp", 10),
            ("PageDown", 11),
            ("Home", 12),
            ("End", 13),
            ("CapsLock", 14),
            ("ScrollLock", 15),
            ("NumLock", 16),
            ("PrintScreen", 17),
            ("Pause", 18),
            ("Menu", 19),
            ("Kp0", 20),
            ("Kp1", 21),
            ("Kp2", 22),
            ("Kp3", 23),
            ("Kp4", 24),
            ("Kp5", 25),
            ("Kp6", 26),
            ("Kp7", 27),
            ("Kp8", 28),
            ("Kp9", 29),
            ("KpDecimal", 30),
            ("KpDivide", 31),
            ("KpMultiply", 32),
            ("KpSubtract", 33),
            ("KpAdd", 34),
            ("KpEnter", 35),
            ("KpEqual", 36),
            ("KpSeparator", 37),
            ("KpLeft", 38),
            ("KpRight", 39),
            ("KpUp", 40),
            ("KpDown", 41),
            ("KpPageUp", 42),
            ("KpPageDown", 43),
            ("KpHome", 44),
            ("KpEnd", 45),
            ("KpInsert", 46),
            ("KpDelete", 47),
            ("KpBegin", 48),
            ("MediaPlay", 49),
            ("MediaPause", 50),
            ("MediaPlayPause", 51),
            ("MediaReverse", 52),
            ("MediaStop", 53),
            ("MediaFastForward", 54),
            ("MediaRewind", 55),
            ("MediaTrackNext", 56),
            ("MediaTrackPrevious", 57),
            ("MediaRecord", 58),
            ("LowerVolume", 59),
            ("RaiseVolume", 60),
            ("MuteVolume", 61),
            ("LeftShift", 62),
            ("LeftControl", 63),
            ("LeftAlt", 64),
            ("LeftSuper", 65),
            ("LeftHyper", 66),
            ("LeftMeta", 67),
            ("RightShift", 68),
            ("RightControl", 69),
            ("RightAlt", 70),
            ("RightSuper", 71),
            ("RightHyper", 72),
            ("RightMeta", 73),
            ("IsoLevel3Shift", 74),
            ("IsoLevel5Shift", 75),
            ("F", 76),
        ],
        samples: vec![
            ("Escape", KeyName::Escape),
            ("Enter", KeyName::Enter),
            ("Tab", KeyName::Tab),
            ("Backspace", KeyName::Backspace),
            ("Insert", KeyName::Insert),
            ("Delete", KeyName::Delete),
            ("Left", KeyName::Left),
            ("Right", KeyName::Right),
            ("Up", KeyName::Up),
            ("Down", KeyName::Down),
            ("PageUp", KeyName::PageUp),
            ("PageDown", KeyName::PageDown),
            ("Home", KeyName::Home),
            ("End", KeyName::End),
            ("CapsLock", KeyName::CapsLock),
            ("ScrollLock", KeyName::ScrollLock),
            ("NumLock", KeyName::NumLock),
            ("PrintScreen", KeyName::PrintScreen),
            ("Pause", KeyName::Pause),
            ("Menu", KeyName::Menu),
            ("Kp0", KeyName::Kp0),
            ("Kp1", KeyName::Kp1),
            ("Kp2", KeyName::Kp2),
            ("Kp3", KeyName::Kp3),
            ("Kp4", KeyName::Kp4),
            ("Kp5", KeyName::Kp5),
            ("Kp6", KeyName::Kp6),
            ("Kp7", KeyName::Kp7),
            ("Kp8", KeyName::Kp8),
            ("Kp9", KeyName::Kp9),
            ("KpDecimal", KeyName::KpDecimal),
            ("KpDivide", KeyName::KpDivide),
            ("KpMultiply", KeyName::KpMultiply),
            ("KpSubtract", KeyName::KpSubtract),
            ("KpAdd", KeyName::KpAdd),
            ("KpEnter", KeyName::KpEnter),
            ("KpEqual", KeyName::KpEqual),
            ("KpSeparator", KeyName::KpSeparator),
            ("KpLeft", KeyName::KpLeft),
            ("KpRight", KeyName::KpRight),
            ("KpUp", KeyName::KpUp),
            ("KpDown", KeyName::KpDown),
            ("KpPageUp", KeyName::KpPageUp),
            ("KpPageDown", KeyName::KpPageDown),
            ("KpHome", KeyName::KpHome),
            ("KpEnd", KeyName::KpEnd),
            ("KpInsert", KeyName::KpInsert),
            ("KpDelete", KeyName::KpDelete),
            ("KpBegin", KeyName::KpBegin),
            ("MediaPlay", KeyName::MediaPlay),
            ("MediaPause", KeyName::MediaPause),
            ("MediaPlayPause", KeyName::MediaPlayPause),
            ("MediaReverse", KeyName::MediaReverse),
            ("MediaStop", KeyName::MediaStop),
            ("MediaFastForward", KeyName::MediaFastForward),
            ("MediaRewind", KeyName::MediaRewind),
            ("MediaTrackNext", KeyName::MediaTrackNext),
            ("MediaTrackPrevious", KeyName::MediaTrackPrevious),
            ("MediaRecord", KeyName::MediaRecord),
            ("LowerVolume", KeyName::LowerVolume),
            ("RaiseVolume", KeyName::RaiseVolume),
            ("MuteVolume", KeyName::MuteVolume),
            ("LeftShift", KeyName::LeftShift),
            ("LeftControl", KeyName::LeftControl),
            ("LeftAlt", KeyName::LeftAlt),
            ("LeftSuper", KeyName::LeftSuper),
            ("LeftHyper", KeyName::LeftHyper),
            ("LeftMeta", KeyName::LeftMeta),
            ("RightShift", KeyName::RightShift),
            ("RightControl", KeyName::RightControl),
            ("RightAlt", KeyName::RightAlt),
            ("RightSuper", KeyName::RightSuper),
            ("RightHyper", KeyName::RightHyper),
            ("RightMeta", KeyName::RightMeta),
            ("IsoLevel3Shift", KeyName::IsoLevel3Shift),
            ("IsoLevel5Shift", KeyName::IsoLevel5Shift),
            ("F", KeyName::F(5)),
        ],
        labels: labels!(
            KeyName,
            [
                KeyName::Escape => "Escape",
                KeyName::Enter => "Enter",
                KeyName::Tab => "Tab",
                KeyName::Backspace => "Backspace",
                KeyName::Insert => "Insert",
                KeyName::Delete => "Delete",
                KeyName::Left => "Left",
                KeyName::Right => "Right",
                KeyName::Up => "Up",
                KeyName::Down => "Down",
                KeyName::PageUp => "PageUp",
                KeyName::PageDown => "PageDown",
                KeyName::Home => "Home",
                KeyName::End => "End",
                KeyName::CapsLock => "CapsLock",
                KeyName::ScrollLock => "ScrollLock",
                KeyName::NumLock => "NumLock",
                KeyName::PrintScreen => "PrintScreen",
                KeyName::Pause => "Pause",
                KeyName::Menu => "Menu",
                KeyName::Kp0 => "Kp0",
                KeyName::Kp1 => "Kp1",
                KeyName::Kp2 => "Kp2",
                KeyName::Kp3 => "Kp3",
                KeyName::Kp4 => "Kp4",
                KeyName::Kp5 => "Kp5",
                KeyName::Kp6 => "Kp6",
                KeyName::Kp7 => "Kp7",
                KeyName::Kp8 => "Kp8",
                KeyName::Kp9 => "Kp9",
                KeyName::KpDecimal => "KpDecimal",
                KeyName::KpDivide => "KpDivide",
                KeyName::KpMultiply => "KpMultiply",
                KeyName::KpSubtract => "KpSubtract",
                KeyName::KpAdd => "KpAdd",
                KeyName::KpEnter => "KpEnter",
                KeyName::KpEqual => "KpEqual",
                KeyName::KpSeparator => "KpSeparator",
                KeyName::KpLeft => "KpLeft",
                KeyName::KpRight => "KpRight",
                KeyName::KpUp => "KpUp",
                KeyName::KpDown => "KpDown",
                KeyName::KpPageUp => "KpPageUp",
                KeyName::KpPageDown => "KpPageDown",
                KeyName::KpHome => "KpHome",
                KeyName::KpEnd => "KpEnd",
                KeyName::KpInsert => "KpInsert",
                KeyName::KpDelete => "KpDelete",
                KeyName::KpBegin => "KpBegin",
                KeyName::MediaPlay => "MediaPlay",
                KeyName::MediaPause => "MediaPause",
                KeyName::MediaPlayPause => "MediaPlayPause",
                KeyName::MediaReverse => "MediaReverse",
                KeyName::MediaStop => "MediaStop",
                KeyName::MediaFastForward => "MediaFastForward",
                KeyName::MediaRewind => "MediaRewind",
                KeyName::MediaTrackNext => "MediaTrackNext",
                KeyName::MediaTrackPrevious => "MediaTrackPrevious",
                KeyName::MediaRecord => "MediaRecord",
                KeyName::LowerVolume => "LowerVolume",
                KeyName::RaiseVolume => "RaiseVolume",
                KeyName::MuteVolume => "MuteVolume",
                KeyName::LeftShift => "LeftShift",
                KeyName::LeftControl => "LeftControl",
                KeyName::LeftAlt => "LeftAlt",
                KeyName::LeftSuper => "LeftSuper",
                KeyName::LeftHyper => "LeftHyper",
                KeyName::LeftMeta => "LeftMeta",
                KeyName::RightShift => "RightShift",
                KeyName::RightControl => "RightControl",
                KeyName::RightAlt => "RightAlt",
                KeyName::RightSuper => "RightSuper",
                KeyName::RightHyper => "RightHyper",
                KeyName::RightMeta => "RightMeta",
                KeyName::IsoLevel3Shift => "IsoLevel3Shift",
                KeyName::IsoLevel5Shift => "IsoLevel5Shift",
                KeyName::F(_) => "F",
            ]
        ),
    }
}
