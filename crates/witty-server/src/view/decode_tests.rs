//! Every view the server builds decodes in a client: text at, and one over, each cap, built from a real model, framed
//! and read back as a client reads it (#199).

use std::time::Duration;
use witty_core::{
    AdapterId, AgentInfo, Branch, GitContext, Launch, MAX_WORKSPACE_TERMINALS, Model, RepoId,
    ReportState, SessionId, SessionRecord, SplitDir, StatusInput, StatusReport, StatusThresholds,
    TerminalContext, TerminalId, UnixSeconds, WindowId,
};
use witty_protocol::{
    BranchView, DesktopServicesView, FrameReader, LayoutNode, MAX_ARG, MAX_COMMAND, MAX_STATUS_MSG,
    MAX_TITLE, ServerMsg, convert, validate_server_msg, write_msg,
};

use super::{ViewInputs, workspace_view};
use crate::overview_view::overview_view;
use crate::router::StatusBoard;

/// `msg` as a client reads it: framed, read back and checked. It must arrive whole and unchanged.
fn read_back(msg: &ServerMsg) -> ServerMsg {
    let mut frame = Vec::new();
    write_msg(&mut frame, msg).expect("the server writes it");
    let got: ServerMsg = FrameReader::new(frame.as_slice())
        .read_msg()
        .expect("the client decodes it")
        .expect("one frame");
    assert_eq!(validate_server_msg(&got), Ok(()), "the client accepts it");
    assert_eq!(&got, msg);
    got
}

/// A path of exactly `len` bytes.
fn path(len: usize) -> String {
    format!("/{}", "p".repeat(len - 1))
}

/// Text at or one over each cap, and what the client must see of it.
struct Case {
    /// A display name of `MAX_TITLE` characters, or one more (two-byte characters).
    name: String,
    /// A path of `MAX_ARG` bytes, or one more.
    path: String,
    /// A status message of `MAX_STATUS_MSG` bytes, or one more whose cut falls inside a character.
    status: String,
    /// A command of `MAX_COMMAND` bytes, or one more.
    command: String,
    over: bool,
}

impl Case {
    fn at() -> Self {
        Self {
            name: "é".repeat(MAX_TITLE),
            path: path(MAX_ARG),
            status: "é".repeat(MAX_STATUS_MSG / 2),
            command: "c".repeat(MAX_COMMAND),
            over: false,
        }
    }

    fn over() -> Self {
        Self {
            name: "é".repeat(MAX_TITLE + 1),
            path: path(MAX_ARG + 1),
            status: format!("a{}", "é".repeat(MAX_STATUS_MSG / 2)),
            command: "c".repeat(MAX_COMMAND + 1),
            over: true,
        }
    }

    /// A display name as the client must see it: cut to `MAX_TITLE` characters.
    fn name_seen(&self) -> String {
        self.name.chars().take(MAX_TITLE).collect()
    }

    /// A path as the client must see it: whole, or absent.
    fn path_seen(&self) -> Option<&str> {
        (!self.over).then_some(self.path.as_str())
    }

    /// A key (a profile name, a command) as the client must see it: whole, or absent.
    fn key_seen<'a>(&self, key: &'a str) -> Option<&'a str> {
        (!self.over).then_some(key)
    }
}

fn git(case: &Case, repo: String) -> GitContext {
    GitContext {
        repo: RepoId::new(repo),
        repo_name: case.name.clone(),
        worktree: Some(case.path.clone()),
        branch: Branch::Named(case.name.clone()),
    }
}

/// A model with one workspace of `case`'s repo and one terminal holding every text at or over its cap, and a
/// status board giving it a status message.
fn model_of(case: &Case) -> (Model, StatusBoard, TerminalId) {
    let mut m = Model::new(Vec::new());
    let launch = Launch {
        profile: Some(case.name.clone()),
        ..Launch::default()
    };
    let (ws, _) = m.new_tab_in_repo(&git(case, case.path.clone()), None, launch, UnixSeconds(1));
    let wk = m.workspace(ws).expect("workspace");
    let t = wk.tabs[wk.active_tab].focused().expect("terminal tab");
    let ctx = TerminalContext {
        git: Some(git(case, case.path.clone())),
    };
    assert!(m.set_context(t, ctx).is_some());
    m.set_cwd(t, case.path.clone());
    m.set_detected_agent(
        t,
        Some(AgentInfo {
            icon: None,
            adapter: AdapterId::generic(),
            name: case.name.clone(),
            // The longest title the agent host passes on: it names the tab, cut.
            title: Some("日".repeat(witty_agents::MAX_TITLE_CHARS)),
            session: None,
        }),
    );
    let mut board = StatusBoard::new(StatusThresholds::default());
    board.register(t, Duration::ZERO);
    let report = StatusInput::Report(StatusReport {
        progress: None,
        state: ReportState::Blocked,
        id: None,
        app: None,
        title: None,
        msg: Some(case.status.clone()),
    });
    board.apply(t, report, Duration::ZERO);
    (m, board, t)
}

fn check_workspace(case: &Case) {
    let (m, board, t) = model_of(case);
    let inputs = ViewInputs::of_status(&board);
    let ws = m.workspaces().next().expect("workspace");
    let msg = read_back(&ServerMsg::Workspace(workspace_view(ws, &m, &inputs)));
    let ServerMsg::Workspace(v) = msg else {
        unreachable!("read back as sent")
    };
    assert_eq!(v.name.as_str(), case.name_seen());
    assert_eq!(v.repo.as_deref(), case.path_seen());
    // The agent's title names the tab, cut to a display name.
    assert_eq!(v.tabs[0].title.as_str(), "日".repeat(MAX_TITLE));
    let term = v.terminals.iter().find(|x| x.id == t.into()).expect("view");
    let agent = term.agent.as_ref().expect("agent");
    assert_eq!(agent.name.as_str(), case.name_seen());
    assert_eq!(
        agent.title.as_deref(),
        Some("日".repeat(MAX_TITLE).as_str())
    );
    assert_eq!(term.profile.as_deref(), case.key_seen(&case.name));
    let status = term.status_msg.as_deref().expect("status message");
    if case.over {
        // The cut at MAX_STATUS_MSG falls inside the last character, which goes whole.
        assert_eq!(status, &case.status[..MAX_STATUS_MSG - 1]);
    } else {
        assert_eq!(status, case.status);
    }
    match &term.context {
        Some(ctx) => {
            assert!(!case.over, "a context with an over-long path is not sent");
            assert_eq!(ctx.repo.as_str(), case.path);
            assert_eq!(ctx.worktree.as_deref(), Some(case.path.as_str()));
            assert_eq!(ctx.repo_name.as_str(), case.name_seen());
            let BranchView::Named(branch) = &ctx.branch else {
                panic!("a named branch, got {:?}", ctx.branch)
            };
            assert_eq!(branch.as_str(), case.name_seen());
        }
        None => assert!(case.over, "a context at the caps is sent"),
    }
}

fn check_overview(case: &Case) {
    let (m, board, t) = model_of(case);
    let inputs = ViewInputs::of_status(&board);
    let view = overview_view(
        &m,
        &inputs,
        &|_| false,
        &|_| false,
        DesktopServicesView::default(),
        None,
    );
    assert!(!view.truncated);
    let msg = read_back(&ServerMsg::Overview(view));
    let ServerMsg::Overview(v) = msg else {
        unreachable!("read back as sent")
    };
    let w = &v.workspaces[0];
    assert_eq!(w.name.as_str(), case.name_seen());
    assert_eq!(w.tabs[0].title.as_str(), "日".repeat(MAX_TITLE));
    let term = &w.tabs[0].terminals[0];
    assert_eq!(term.view.id, t.into());
    assert_eq!(term.view.title.as_str(), "日".repeat(MAX_TITLE));
    assert_eq!(term.view.cwd.as_deref(), case.path_seen());
}

fn check_closed_sessions(case: &Case) {
    let record = SessionRecord {
        id: SessionId::from(1),
        cwd: Some(case.path.clone()),
        title: case.name.clone(),
        closed_at_unix: UnixSeconds(1),
        last_command: Some(case.command.clone()),
        agent: None,
        profile: Some(case.name.clone()),
    };
    let msg = read_back(&ServerMsg::ClosedSessions(convert::session_views(&[
        record,
    ])));
    let ServerMsg::ClosedSessions(list) = msg else {
        unreachable!("read back as sent")
    };
    let s = &list[0];
    assert_eq!(s.title.as_str(), case.name_seen());
    // A closed session with an over-long folder keeps the rest of its record.
    assert_eq!(s.cwd.as_deref(), case.path_seen());
    assert_eq!(s.last_command.as_deref(), case.key_seen(&case.command));
    assert_eq!(s.profile.as_deref(), case.key_seen(&case.name));
}

#[test]
fn every_built_view_decodes() {
    for case in [Case::at(), Case::over()] {
        check_workspace(&case);
        check_overview(&case);
        check_closed_sessions(&case);
    }
}

/// A workspace at the cap: a tab of three panes, a scratch terminal, and one-terminal tabs to fill it.
fn full_model() -> (Model, StatusBoard) {
    let mut m = Model::new(Vec::new());
    let (ws, _) = m.attach_window(WindowId::from(1)).expect("attached");
    let first = m.workspace(ws).expect("workspace").tabs[0]
        .focused()
        .expect("terminal tab");
    m.split(ws, first, SplitDir::Right, None);
    let second = m.workspace(ws).expect("workspace").tabs[0]
        .focused()
        .expect("terminal tab");
    m.split(ws, second, SplitDir::Down, None);
    m.toggle_scratch(ws, None);
    while m.room(ws) > 0 {
        m.new_tab(ws, None);
    }
    let mut board = StatusBoard::new(StatusThresholds::default());
    for t in m.workspace(ws).expect("workspace").terminals() {
        board.register(t, Duration::ZERO);
    }
    (m, board)
}

#[test]
fn a_full_workspace_view_decodes_whole() {
    let (m, board) = full_model();
    let wk = m.workspaces().next().expect("workspace");
    assert_eq!(wk.terminals().len(), MAX_WORKSPACE_TERMINALS);
    assert_eq!(wk.tabs[0].terminals().len(), 3);
    let inputs = ViewInputs::of_status(&board);
    let msg = read_back(&ServerMsg::Workspace(workspace_view(wk, &m, &inputs)));
    let ServerMsg::Workspace(v) = msg else {
        unreachable!("read back as sent")
    };
    assert_eq!(v.tabs.len(), wk.tabs.len());
    assert_eq!(v.terminals.len(), MAX_WORKSPACE_TERMINALS);
    let has_view = |t: witty_protocol::TerminalId| v.terminals.iter().any(|x| x.id == t);
    let leaves = v.tabs.iter().flat_map(|tab| tab.nodes().iter());
    for node in leaves {
        if let LayoutNode::Leaf(leaf) = node {
            assert!(has_view(*leaf), "leaf {leaf:?} has no terminal view");
        }
    }
    let scratch = v.scratch.as_ref().expect("the scratch terminal").term;
    assert!(has_view(scratch), "the scratch terminal has a view");
}
