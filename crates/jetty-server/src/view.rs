//! Conversions from the domain model to wire views.

use jetty_core::{Cwd, DEFAULT_TITLE, Model, Tab, TerminalId, Workspace};
use jetty_protocol::{
    AgentView, LayoutView, MAX_WORKSPACE_TERMINALS, ScratchView, StatusView, TabView, TerminalView,
    WireName, WirePath, WireText, WireVec, WorkspaceView, convert,
};

use crate::router::StatusBoard;

/// The OS-reported working folder of a running terminal
/// (`TerminalIo::cwd`), for terminals whose shell reports none.
pub(crate) type CwdOf<'a> = &'a dyn Fn(TerminalId) -> Option<String>;

/// What a workspace view reads besides the model. Later fields go here, not
/// into new parameters.
pub(crate) struct ViewInputs<'a> {
    /// Folders the OS reports.
    pub(crate) cwd_of: CwdOf<'a>,
    /// Terminal statuses (and their status records' titles).
    pub(crate) status: &'a StatusBoard,
}

/// The full view of a workspace, as sent on attach and on every change. A workspace holds at most
/// [`MAX_WORKSPACE_TERMINALS`] terminals (core invariant 7), and so at most that many tabs: the view is always whole,
/// and the `take`s only state the wire's cap.
pub(crate) fn workspace_view(
    wk: &Workspace,
    model: &Model,
    inputs: &ViewInputs<'_>,
) -> WorkspaceView {
    WorkspaceView {
        id: wk.id.into(),
        name: WireName::cut(wk.name.as_str()),
        tabs: WireVec::cut(
            wk.tabs
                .iter()
                .take(MAX_WORKSPACE_TERMINALS)
                .map(|tab| tab_view(tab, model, inputs))
                .collect(),
        ),
        active_tab: u32::try_from(wk.active_tab).unwrap_or(u32::MAX),
        scratch: wk.scratch.as_ref().map(|s| ScratchView {
            term: s.terminal.into(),
            shown: s.shown,
        }),
        terminals: terminal_views(wk, model, inputs.status),
        repo: wk.repo.as_ref().and_then(|r| WirePath::new(r.as_str())),
    }
}

fn tab_view(tab: &Tab, model: &Model, inputs: &ViewInputs<'_>) -> TabView {
    TabView {
        id: tab.id.into(),
        title: WireName::cut(tab_title(tab, model, inputs)),
        layout: LayoutView::from(&tab.layout),
        focused: tab.focused.into(),
        status: inputs.status.tab_status(tab).into(),
    }
}

/// Every terminal of `wk` (the scratch terminal last) with its context, if
/// one is known, its status and its detected agent. All of them: a workspace
/// holds at most [`MAX_WORKSPACE_TERMINALS`] (core invariant 7).
fn terminal_views(
    wk: &Workspace,
    model: &Model,
    status: &StatusBoard,
) -> WireVec<TerminalView, MAX_WORKSPACE_TERMINALS> {
    WireVec::cut(
        wk.terminals()
            .into_iter()
            .take(MAX_WORKSPACE_TERMINALS)
            .map(|t| terminal_view(t, model, status))
            .collect(),
    )
}

/// One terminal's view: its status, detected agent, context (if one is
/// known) and profile. The workspace view and the Overview both send it.
pub(crate) fn terminal_view(t: TerminalId, model: &Model, status: &StatusBoard) -> TerminalView {
    let info = model.terminal(t);
    TerminalView {
        context: info
            .and_then(|i| i.context.as_ref())
            .and_then(convert::context_view),
        // A name the wire cannot carry (from an old session file) is left out:
        // it would name no profile anyway.
        profile: info
            .and_then(|i| i.profile.as_deref())
            .and_then(convert::profile_name),
        ..status_terminal_view(t, model, status)
    }
}

/// One terminal's status part of its view (its status and detected agent):
/// no context.
fn status_terminal_view(t: TerminalId, model: &Model, status: &StatusBoard) -> TerminalView {
    TerminalView {
        id: t.into(),
        context: None,
        status: status.status(t).into(),
        status_msg: status.message(t).map(WireText::cut),
        agent: model
            .terminal(t)
            .and_then(|i| i.detected.as_ref())
            .map(AgentView::from),
        profile: None,
        // Core holds only commands within the wire's cap; a command is never cut (Run would type another).
        held_command: model
            .terminal(t)
            .and_then(|i| i.held.as_deref())
            .and_then(|c| WireText::try_new(c).ok()),
    }
}

/// Logs at `warn` when a view is cut at a cap (#123): once when the cut starts, not again while it lasts (a view
/// is built on every publish), and again after a view has fit once more.
#[derive(Debug, Default)]
pub(crate) struct CutWarning {
    warned: bool,
}

impl CutWarning {
    /// Notes whether the `view` just built was `cut` at `cap`; whether this call logged.
    pub(crate) fn note(&mut self, cut: bool, view: &'static str, cap: usize) -> bool {
        if !cut {
            self.warned = false;
            return false;
        }
        if std::mem::replace(&mut self.warned, true) {
            return false;
        }
        tracing::warn!(view, cap, "a view is over its cap; the rest is left out");
        true
    }
}

/// The statuses a workspace view shows: each tab's, then each terminal's
/// (its view with its detected agent, without the context, which is not a
/// status). Compared with what a client was last sent, so a status change
/// that shows nothing new sends no view.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct StatusParts {
    tabs: Vec<StatusView>,
    terminals: Vec<TerminalView>,
}

impl StatusParts {
    /// The statuses `view` shows.
    pub(crate) fn of(view: &WorkspaceView) -> Self {
        Self {
            tabs: view.tabs.iter().map(|t| t.status).collect(),
            terminals: view
                .terminals
                .iter()
                .map(|t| {
                    let mut t = t.clone();
                    t.context = None;
                    t
                })
                .collect(),
        }
    }
}

/// The statuses [`workspace_view`] would show for `wk` now.
pub(crate) fn status_parts(wk: &Workspace, model: &Model, status: &StatusBoard) -> StatusParts {
    StatusParts {
        tabs: wk
            .tabs
            .iter()
            .map(|tab| status.tab_status(tab).into())
            .collect(),
        terminals: wk
            .terminals()
            .into_iter()
            .map(|t| status_terminal_view(t, model, status))
            .collect(),
    }
}

/// A tab's title, first of: its custom title, else its focused
/// terminal's [`terminal_title`].
pub(crate) fn tab_title(tab: &Tab, model: &Model, inputs: &ViewInputs<'_>) -> String {
    if let Some(t) = &tab.custom_title {
        return t.clone();
    }
    terminal_title(tab.focused, model, inputs)
}

/// A terminal's title, first of: its detected agent's session name
/// (the adapter's title, never its display name, which is for the UI); the
/// title of its root status record (OSC 7501); its title from the program
/// (OSC 0/2); the last part of its folder ([`terminal_cwd`]); `terminal`.
pub(crate) fn terminal_title(t: TerminalId, model: &Model, inputs: &ViewInputs<'_>) -> String {
    let info = model.terminal(t);
    if let Some(title) = info
        .and_then(|i| i.detected.as_ref())
        .and_then(|a| a.title.as_deref())
        .filter(|t| !t.is_empty())
    {
        return title.to_owned();
    }
    if let Some(title) = inputs.status.title(t).filter(|t| !t.is_empty()) {
        return title.to_owned();
    }
    if let Some(title) = info
        .map(|i| i.title.as_str())
        .filter(|t| !t.is_empty() && *t != DEFAULT_TITLE)
    {
        return title.to_owned();
    }
    terminal_cwd(t, model, inputs.cwd_of)
        .as_deref()
        .and_then(folder_name)
        .unwrap_or_else(|| DEFAULT_TITLE.to_owned())
}

/// A terminal's folder: as its shell reported it (OSC 7), else as the OS
/// reports it now, else as last observed.
pub(crate) fn terminal_cwd(t: TerminalId, model: &Model, cwd_of: CwdOf<'_>) -> Option<String> {
    match model.terminal(t).map(|i| &i.cwd) {
        Some(Cwd::Reported(p)) => Some(p.clone()),
        Some(Cwd::Observed(p)) => cwd_of(t).or_else(|| Some(p.clone())),
        _ => cwd_of(t),
    }
}

/// The last part of a folder path (`/` for the root); `None` if empty.
fn folder_name(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return path.starts_with('/').then(|| "/".to_owned());
    }
    trimmed.rsplit('/').next().map(str::to_owned)
}

#[cfg(test)]
mod decode_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use jetty_core::{Branch, SplitDir, TerminalId, UnixSeconds, WindowId};
    use jetty_protocol::LayoutNode;

    #[test]
    fn a_cut_warns_once_until_the_view_fits_again() {
        let mut warning = CutWarning::default();
        assert!(!warning.note(false, "overview", 1));
        assert!(warning.note(true, "overview", 1), "the first cut warns");
        assert!(
            !warning.note(true, "overview", 1),
            "a cut that lasts does not warn again"
        );
        assert!(!warning.note(false, "overview", 1));
        assert!(
            warning.note(true, "overview", 1),
            "a new cut after a fit warns"
        );
    }

    #[test]
    fn view_uses_custom_then_terminal_title_and_flat_layout() {
        let board = board();
        let mut m = Model::new(Vec::new());
        let (ws, _) = m.attach_window(WindowId::from(100)).unwrap();
        let t = active_terminal(&m, ws);
        m.set_title(t, "vim".into());
        m.split(ws, t, SplitDir::Down, None);
        let wk = m.workspace(ws).expect("workspace");
        let v = workspace_view(wk, &m, &inputs(&|_| None, &board));
        assert_eq!(v.name, wk.name);
        assert!(v.name.contains('-'), "{}", v.name);
        assert_eq!(v.tabs.len(), 1);
        assert_eq!(v.tabs[0].layout.nodes.len(), 3);
        assert!(matches!(
            v.tabs[0].layout.nodes[0],
            LayoutNode::Split { .. }
        ));
        // The new pane has focus and the default title.
        assert_eq!(v.tabs[0].title, "terminal");

        let tab = wk.tabs[0].id;
        m.rename_tab(ws, tab, Some("build".into()));
        let v = workspace_view(
            m.workspace(ws).expect("workspace"),
            &m,
            &inputs(&|_| None, &board),
        );
        assert_eq!(v.tabs[0].title, "build");
    }

    #[test]
    fn tab_title_falls_back_to_the_folder_then_terminal() {
        let board = board();
        let mut m = Model::new(Vec::new());
        let (ws, _) = m.attach_window(WindowId::from(100)).unwrap();
        let t = active_terminal(&m, ws);
        let title = |m: &Model, io: Option<&str>| {
            let io = io.map(str::to_owned);
            let wk = m.workspace(ws).expect("workspace");
            workspace_view(wk, m, &inputs(&|_| io.clone(), &board)).tabs[0]
                .title
                .clone()
        };
        // Nothing known.
        assert_eq!(title(&m, None), "terminal");
        // The folder the OS reports, when the shell reports none.
        assert_eq!(title(&m, Some("/home/me/proj")), "proj");
        assert_eq!(title(&m, Some("/")), "/");
        // A folder the shell reported (OSC 7) comes first.
        m.set_cwd(t, "/srv/www/".into());
        assert_eq!(title(&m, Some("/home/me/proj")), "www");
        // A program's title beats the folder; resetting it brings the folder back.
        m.set_title(t, "vim".into());
        assert_eq!(title(&m, Some("/home/me/proj")), "vim");
        m.set_title(t, jetty_core::DEFAULT_TITLE.into());
        assert_eq!(title(&m, None), "www");
        // A custom title beats everything.
        let tab = m.workspace(ws).expect("workspace").tabs[0].id;
        m.rename_tab(ws, tab, Some("build".into()));
        assert_eq!(title(&m, Some("/x")), "build");
    }

    #[test]
    fn a_terminal_view_names_its_profile() {
        let mut m = Model::new(Vec::new());
        let (ws, _) = m.attach_window(WindowId::from(100)).expect("attach");
        let plain = active_terminal(&m, ws);
        let launch = jetty_core::Launch {
            profile: Some("Notes".into()),
            ..jetty_core::Launch::default()
        };
        m.new_tab_with(ws, None, launch);
        let profiled = active_terminal(&m, ws);
        let v = workspace_view(
            m.workspace(ws).expect("workspace"),
            &m,
            &inputs(&|_| None, &board()),
        );
        let profile = |t: TerminalId| {
            v.terminals
                .iter()
                .find(|x| x.id == t.into())
                .and_then(|x| x.profile.clone())
        };
        assert_eq!(profile(plain), None);
        assert_eq!(profile(profiled).as_deref(), Some("Notes"));
    }

    #[test]
    fn view_lists_every_terminal_with_its_context() {
        use jetty_core::{Branch, GitContext, RepoId, TerminalContext};
        use jetty_protocol::BranchView;

        let mut m = Model::new(Vec::new());
        let (ws, _) = m.attach_window(WindowId::from(100)).unwrap();
        let first = active_terminal(&m, ws);
        m.new_tab(ws, None);
        let second = active_terminal(&m, ws);
        m.toggle_scratch(ws, None);
        let scratch = m
            .workspace(ws)
            .and_then(|wk| wk.scratch)
            .expect("scratch")
            .terminal;
        let ctx = TerminalContext {
            git: Some(GitContext {
                repo: RepoId::new("/r/jetty/.git".into()),
                repo_name: "jetty".into(),
                worktree: Some("/r/jetty".into()),
                branch: Branch::Named("main".into()),
            }),
        };
        assert!(m.set_context(second, ctx).is_some());
        // A terminal whose folder is in no repository has no context either.
        assert!(m.set_context(first, TerminalContext::default()).is_some());

        let v = workspace_view(
            m.workspace(ws).expect("workspace"),
            &m,
            &inputs(&|_| None, &board()),
        );
        let ids: Vec<u64> = v.terminals.iter().map(|t| t.id.0).collect();
        assert_eq!(ids, [first.get(), second.get(), scratch.get()]);
        assert_eq!(v.terminals[0].context, None);
        assert_eq!(v.terminals[2].context, None);
        let c = v.terminals[1].context.as_ref().expect("context");
        assert_eq!(
            c.branch,
            BranchView::Named(jetty_protocol::WireName::cut("main"))
        );
        assert_eq!(c.repo, "/r/jetty/.git");
        assert_eq!(c.repo_name, "jetty");
        assert_eq!(c.worktree.as_deref(), Some("/r/jetty"));
        assert_eq!(v.repo, None);
    }

    #[test]
    fn workspace_view_of_a_long_repo_name_is_valid() {
        use jetty_core::{GitContext, Launch, RepoId};
        use jetty_protocol::{ServerMsg, validate_server_msg};
        let mut m = Model::new(Vec::new());
        let git = GitContext {
            repo: RepoId::new("/x/.git".into()),
            repo_name: "\u{e9}".repeat(300),
            worktree: Some("/x".into()),
            branch: Branch::Unknown,
        };
        let (first, _) = m.new_tab_in_repo(&git, None, Launch::default(), UnixSeconds(1));
        let other = GitContext {
            repo: RepoId::new("/y/.git".into()),
            ..git.clone()
        };
        let (second, _) = m.new_tab_in_repo(&other, None, Launch::default(), UnixSeconds(1));
        for ws in [first, second] {
            let v = workspace_view(
                m.workspace(ws).expect("workspace"),
                &m,
                &inputs(&|_| None, &board()),
            );
            assert_eq!(validate_server_msg(&ServerMsg::Workspace(v)), Ok(()));
        }
    }

    #[test]
    fn agent_session_name_beats_program_title_but_not_custom() {
        use jetty_core::{
            AdapterId, AgentInfo, AgentSessionId, ReportState, StatusInput, StatusReport,
        };
        use jetty_protocol::AgentView;
        use std::time::Duration;

        let mut board = board();
        let mut m = Model::new(Vec::new());
        let (ws, _) = m.attach_window(WindowId::from(100)).unwrap();
        let t = active_terminal(&m, ws);
        board.register(t, Duration::ZERO);
        m.set_cwd(t, "/srv/proj".into());
        let view = |m: &Model, board: &StatusBoard| {
            let wk = m.workspace(ws).expect("workspace");
            workspace_view(wk, m, &inputs(&|_| None, board))
        };
        assert_eq!(view(&m, &board).tabs[0].title, "proj");
        // A detected agent with no session name leaves the title alone: its
        // display name is for the UI (`TerminalView.agent`), never the tab.
        m.set_detected_agent(
            t,
            Some(AgentInfo {
                adapter: AdapterId::generic(),
                name: "Generic".into(),
                title: None,
                session: None,
            }),
        );
        let v = view(&m, &board);
        assert_eq!(v.tabs[0].title, "proj");
        let mut want = AgentView::default();
        want.adapter = jetty_protocol::WireText::cut("generic");
        want.name = jetty_protocol::WireName::cut("Generic");
        assert_eq!(v.terminals[0].agent, Some(want.clone()));
        m.set_title(t, "vim".into());
        assert_eq!(view(&m, &board).tabs[0].title, "vim");
        // A status record's root title beats the program title.
        let report = StatusInput::Report(StatusReport {
            state: ReportState::Working,
            id: None,
            app: Some("tool".into()),
            title: Some("indexing".into()),
            msg: None,
        });
        board.apply(t, report, Duration::ZERO);
        assert_eq!(view(&m, &board).tabs[0].title, "indexing");
        // An empty session name counts as none.
        m.set_agent_title(t, String::new());
        assert_eq!(view(&m, &board).tabs[0].title, "indexing");
        // The agent's session name beats both.
        m.set_agent_title(t, "fix the build".into());
        m.set_agent_session(t, AgentSessionId::new("s-1").expect("id"));
        let v = view(&m, &board);
        assert_eq!(v.tabs[0].title, "fix the build");
        want.title = Some(jetty_protocol::WireName::cut("fix the build"));
        want.session_id = Some(jetty_protocol::WireText::cut("s-1"));
        assert_eq!(v.terminals[0].agent, Some(want));
        let wk = m.workspace(ws).expect("workspace");
        assert_eq!(status_parts(wk, &m, &board), StatusParts::of(&v));
        // A custom title beats everything.
        let tab = wk.tabs[0].id;
        m.rename_tab(ws, tab, Some("build".into()));
        assert_eq!(view(&m, &board).tabs[0].title, "build");
    }

    #[test]
    fn view_carries_tab_and_terminal_status() {
        use jetty_core::{ReportState, StatusInput, StatusReport, StatusThresholds};
        use jetty_protocol::{MAX_STATUS_MSG, StatusView};
        use std::time::Duration;

        let mut m = Model::new(Vec::new());
        let (ws, _) = m.attach_window(WindowId::from(100)).unwrap();
        let a = active_terminal(&m, ws);
        m.split(ws, a, SplitDir::Down, None);
        m.toggle_scratch(ws, None);
        let wk = m.workspace(ws).expect("workspace");
        let terms = wk.terminals();
        assert_eq!(terms.len(), 3, "two tab terminals and the scratch");
        let mut board = StatusBoard::new(StatusThresholds::default());
        for t in &terms {
            board.register(*t, Duration::ZERO);
        }
        let report = |state, msg: Option<String>| {
            StatusInput::Report(StatusReport {
                state,
                id: None,
                app: None,
                title: None,
                msg,
            })
        };
        // A message over the wire cap is cut at a character boundary.
        let long = "é".repeat(MAX_STATUS_MSG);
        board.apply(a, report(ReportState::Blocked, Some(long)), Duration::ZERO);
        let scratch = terms[2];
        board.apply(scratch, report(ReportState::Error, None), Duration::ZERO);
        let inputs = ViewInputs {
            cwd_of: &|_| None,
            status: &board,
        };
        let v = workspace_view(wk, &m, &inputs);
        assert_eq!(v.tabs[0].status, StatusView::NeedsYou);
        let ids: Vec<u64> = v.terminals.iter().map(|t| t.id.0).collect();
        assert_eq!(ids, terms.iter().map(|t| t.get()).collect::<Vec<_>>());
        let ta = &v.terminals[0];
        assert_eq!(ta.status, StatusView::NeedsYou);
        let msg = ta.status_msg.as_deref().expect("message");
        assert_eq!(msg.len(), MAX_STATUS_MSG);
        assert!(msg.chars().all(|c| c == 'é'));
        assert_eq!(v.terminals[1].status, StatusView::Idle);
        assert_eq!(v.terminals[2].status, StatusView::Failed);
        assert_eq!(status_parts(wk, &m, &board), StatusParts::of(&v));
    }

    fn inputs<'a>(cwd_of: CwdOf<'a>, status: &'a StatusBoard) -> ViewInputs<'a> {
        ViewInputs { cwd_of, status }
    }

    fn board() -> StatusBoard {
        StatusBoard::new(jetty_core::StatusThresholds::default())
    }

    fn active_terminal(m: &Model, ws: jetty_core::WorkspaceId) -> TerminalId {
        let wk = m.workspace(ws).expect("workspace");
        wk.tabs[wk.active_tab].focused
    }
}
