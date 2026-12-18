//! The Overview: every workspace, shown or detached, with its tabs and
//! terminals, as subscribed windows, empty windows and the tray see it.

use witty_core::{Model, Tab, TerminalId, Workspace};
use witty_protocol::{
    AttentionView, CrashProtectionOffView, DesktopServicesView, MAX_OVERVIEW_TERMINALS,
    MAX_WORKSPACES, OverviewTab, OverviewTerminal, OverviewView, OverviewWorkspace, WireName,
    WirePath, WireVec,
};

use crate::view::{ViewInputs, tab_title, terminal_cwd, terminal_title, terminal_view};

/// Per-terminal answers the Overview needs from the router.
struct Facts<'a> {
    inputs: &'a ViewInputs<'a>,
    looking: &'a dyn Fn(TerminalId) -> bool,
    busy: &'a dyn Fn(TerminalId) -> bool,
}

// Each terminal and each Git tab costs one entry. Every listed workspace therefore uses at least one.
const _: () = assert!(MAX_WORKSPACES >= MAX_OVERVIEW_TERMINALS);

/// What is left of the Overview's terminal budget as it is built, and whether anything did not fit.
struct Room {
    terminals: usize,
    cut: bool,
}

impl Room {
    /// Admits one more workspace or tab if a terminal is left for it to show, taking nothing from the budget. When
    /// none is left, marks the view cut and returns `false`.
    fn admit(&mut self) -> bool {
        if self.terminals == 0 {
            self.cut = true;
            return false;
        }
        true
    }

    /// Takes one terminal from the budget; `false`, marking the view cut, when none is left.
    fn terminal(&mut self) -> bool {
        if !self.admit() {
            return false;
        }
        self.terminals -= 1;
        true
    }
}

/// The Overview of `model` now, workspaces in id order. `looking` says whether someone is looking at a terminal
/// (`Router::looking`), `busy` whether closing it would end a running program; `desktop` is what the tray helper
/// last reported, `crash_protection_off` why crash protection is off, if it is. Titles are cut and over-long folders
/// left out by the capped wire types. The view stops, in build order, at [`MAX_OVERVIEW_TERMINALS`] terminals (#123),
/// and lists a workspace or tab only while a terminal is left for it, so it also stays within [`MAX_WORKSPACES`]
/// workspaces and [`MAX_OVERVIEW_TERMINALS`] tabs. `truncated` is `true` when anything was left out.
pub(crate) fn overview_view(
    model: &Model,
    inputs: &ViewInputs<'_>,
    looking: &dyn Fn(TerminalId) -> bool,
    busy: &dyn Fn(TerminalId) -> bool,
    desktop: DesktopServicesView,
    crash_protection_off: Option<CrashProtectionOffView>,
) -> OverviewView {
    let facts = Facts {
        inputs,
        looking,
        busy,
    };
    let mut room = Room {
        terminals: MAX_OVERVIEW_TERMINALS,
        cut: false,
    };
    let mut workspaces = Vec::new();
    for wk in model.workspaces() {
        if !room.admit() {
            break;
        }
        workspaces.push(workspace(wk, model, &facts, &mut room));
    }
    OverviewView {
        workspaces: WireVec::cut(workspaces),
        desktop,
        truncated: room.cut,
        crash_protection_off,
    }
}

fn workspace(
    wk: &Workspace,
    model: &Model,
    facts: &Facts<'_>,
    room: &mut Room,
) -> OverviewWorkspace {
    let mut tabs = Vec::new();
    for tab in &wk.tabs {
        if !room.admit() {
            break;
        }
        tabs.push(tab_of(tab, wk, model, facts, room));
    }
    OverviewWorkspace {
        id: wk.id.into(),
        name: WireName::cut(wk.name.as_str()),
        window: wk.shown_in.map(Into::into),
        detached_at_unix: wk.detached_at.map(|t| t.0),
        active_tab: u32::try_from(wk.active_tab).unwrap_or(u32::MAX),
        tabs: WireVec::cut(tabs),
        scratch_terminal: wk
            .scratch
            .filter(|_| room.terminal())
            .map(|s| terminal(s.terminal, model, facts)),
    }
}

fn tab_of(
    tab: &Tab,
    wk: &Workspace,
    model: &Model,
    facts: &Facts<'_>,
    room: &mut Room,
) -> OverviewTab {
    let mut terminals = Vec::new();
    if tab.git().is_some() {
        room.terminal();
    }
    for t in tab.terminals() {
        if !room.terminal() {
            break;
        }
        terminals.push(terminal(t, model, facts));
    }
    OverviewTab {
        id: tab.id.into(),
        title: WireName::cut(tab_title(tab, wk, model, facts.inputs)),
        status: facts.inputs.status.tab_status(tab).into(),
        terminals: WireVec::cut(terminals),
    }
}

fn terminal(t: TerminalId, model: &Model, facts: &Facts<'_>) -> OverviewTerminal {
    let inputs = facts.inputs;
    OverviewTerminal {
        view: terminal_view(t, model, inputs.status),
        title: WireName::cut(terminal_title(t, model, inputs)),
        cwd: terminal_cwd(t, model).and_then(WirePath::new),
        attention: model
            .terminal(t)
            .map_or(AttentionView::Normal, |i| i.attention.into()),
        looking: (facts.looking)(t),
        busy: (facts.busy)(t),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use witty_core::{
        Attention, ReportState, SplitDir, StatusInput, StatusReport, StatusThresholds, UnixSeconds,
        WindowId,
    };
    use witty_protocol::{AttentionView, MAX_OVERVIEW_TERMINALS, StatusView};

    use super::*;
    use crate::router::StatusBoard;

    fn board_for(m: &Model) -> StatusBoard {
        let mut board = StatusBoard::new(StatusThresholds::default());
        for wk in m.workspaces() {
            for t in wk.terminals() {
                board.register(t, Duration::ZERO);
            }
        }
        board
    }

    fn view(m: &Model, board: &StatusBoard, looking: &dyn Fn(TerminalId) -> bool) -> OverviewView {
        let inputs = ViewInputs { status: board };
        let v = overview_view(
            m,
            &inputs,
            looking,
            &|_| false,
            DesktopServicesView::default(),
            None,
        );
        assert!(!v.truncated, "under the caps nothing is cut");
        v
    }

    fn active(m: &Model, ws: witty_core::WorkspaceId) -> TerminalId {
        let wk = m.workspace(ws).expect("workspace");
        wk.tabs[wk.active_tab].focused().expect("terminal tab")
    }

    #[test]
    fn view_lists_shown_and_detached_workspaces() {
        let mut m = Model::new(Vec::new());
        let (shown, _) = m.attach_window(WindowId::from(1)).unwrap();
        let (gone, _) = m.attach_window(WindowId::from(2)).unwrap();
        m.new_tab(gone, None);
        m.detach_window(WindowId::from(2), UnixSeconds(42));
        m.rename_workspace(gone, "later".into());
        let board = board_for(&m);
        let v = view(&m, &board, &|_| false);

        let ids: Vec<u64> = v.workspaces.iter().map(|w| w.id.0).collect();
        assert_eq!(ids, [shown.get(), gone.get()], "id order");
        let (a, b) = (&v.workspaces[0], &v.workspaces[1]);
        assert_eq!(a.window, Some(WindowId::from(1).into()));
        assert_eq!(a.detached_at_unix, None);
        assert_eq!(a.tabs.len(), 1);
        assert_eq!(b.window, None);
        assert_eq!(b.detached_at_unix, Some(42));
        assert_eq!(b.name, "later");
        assert_eq!(b.tabs.len(), 2);
        assert_eq!(b.active_tab, 1);
        let wk = m.workspace(gone).expect("workspace");
        for (tab, model_tab) in b.tabs.iter().zip(&wk.tabs) {
            assert_eq!(tab.id, model_tab.id.into());
            assert_eq!(tab.title, "terminal");
            let terms: Vec<u64> = tab.terminals.iter().map(|t| t.view.id.0).collect();
            assert_eq!(terms, [model_tab.focused().expect("terminal tab").get()]);
        }
        assert_eq!(v.desktop, DesktopServicesView::default());
    }

    /// Every terminal id in `v`, in build order (each tab's, then the workspace's scratch).
    fn terminal_ids(v: &OverviewView) -> Vec<u64> {
        v.workspaces
            .iter()
            .flat_map(|w| {
                w.tabs
                    .iter()
                    .flat_map(|t| t.terminals.iter())
                    .chain(&w.scratch_terminal)
                    .map(|t| t.view.id.0)
            })
            .collect()
    }

    /// `v` as a client reads it: framed, decoded and checked.
    fn read_back(v: &OverviewView) {
        let msg = witty_protocol::ServerMsg::Overview(v.clone());
        let mut frame = Vec::new();
        witty_protocol::write_msg(&mut frame, &msg).expect("written");
        let got: witty_protocol::ServerMsg = witty_protocol::FrameReader::new(frame.as_slice())
            .read_msg()
            .expect("decoded")
            .expect("one frame");
        assert_eq!(witty_protocol::validate_server_msg(&got), Ok(()));
        assert_eq!(got, msg);
    }

    /// A model at the Overview's terminal cap: one workspace shown with one terminal, the rest in a second one,
    /// detached, one tab each. Returns the model and the two workspaces.
    fn at_the_cap() -> (Model, witty_core::WorkspaceId, witty_core::WorkspaceId) {
        let mut m = Model::new(Vec::new());
        let (shown, _) = m.attach_window(WindowId::from(1)).unwrap();
        let (gone, _) = m.attach_window(WindowId::from(2)).unwrap();
        for _ in 2..MAX_OVERVIEW_TERMINALS {
            m.new_tab(gone, None);
        }
        m.detach_window(WindowId::from(2), UnixSeconds(42));
        (m, shown, gone)
    }

    /// The Overview of `m`, and whether it was cut.
    fn build(m: &Model) -> OverviewView {
        let board = board_for(m);
        let inputs = ViewInputs { status: &board };
        overview_view(
            m,
            &inputs,
            &|_| false,
            &|_| false,
            DesktopServicesView::default(),
            None,
        )
    }

    #[test]
    fn an_overview_over_the_cap_is_cut() {
        let (mut m, shown, gone) = at_the_cap();
        let at = build(&m);
        assert!(!at.truncated, "at the cap nothing is cut");
        assert_eq!(terminal_ids(&at).len(), MAX_OVERVIEW_TERMINALS);
        read_back(&at);

        // One over, in a workspace built last: it is left out whole.
        let (late, _) = m
            .attach_window_to_new(WindowId::from(3), None, witty_core::Launch::default())
            .unwrap();
        let v = build(&m);
        assert!(v.truncated);
        assert_eq!(
            v.workspaces, at.workspaces,
            "the view stops where the cap is reached"
        );
        assert!(v.workspaces.iter().all(|w| w.id != late.into()));
        read_back(&v);

        // One over, in the first workspace built: the last terminal in build order goes instead.
        let (mut m, _, _) = at_the_cap();
        let first = active(&m, shown);
        m.split(shown, first, SplitDir::Right, None);
        let v = build(&m);
        assert!(v.truncated);
        let ids = terminal_ids(&v);
        assert_eq!(ids.len(), MAX_OVERVIEW_TERMINALS);
        assert_eq!(&ids[..2], &[first.get(), active(&m, shown).get()]);
        let wk = m.workspace(gone).expect("workspace");
        let last = wk
            .tabs
            .last()
            .expect("tab")
            .focused()
            .expect("terminal tab");
        assert!(!ids.contains(&last.get()), "the last terminal built is cut");
        // The workspace keeps the tabs that fit, each with its terminal.
        let w = v
            .workspaces
            .iter()
            .find(|w| w.id == gone.into())
            .expect("listed");
        assert_eq!(w.tabs.len(), wk.tabs.len() - 1);
        assert!(w.tabs.iter().all(|t| t.terminals.len() == 1));
        read_back(&v);
    }

    #[test]
    fn git_only_workspaces_count_against_the_overview_budget() {
        let (mut m, first, _) = at_the_cap();
        let t = active(&m, first);
        m.open_git(
            first,
            witty_core::GitTab::new(Some("/harbor".into()), None),
            false,
        );
        m.terminal_exited(t, UnixSeconds(22));
        let full = build(&m);
        assert!(!full.truncated);
        assert_eq!(full.workspaces[0].tabs[0].title.as_str(), "Git · harbor");
        assert!(full.workspaces[0].tabs[0].terminals.is_empty());
        m.open_git(first, witty_core::GitTab::new(None, None), false);
        let cut = build(&m);
        assert!(cut.truncated);
        assert_eq!(terminal_ids(&cut).len(), MAX_OVERVIEW_TERMINALS - 2);
        read_back(&cut);
    }

    /// Past the terminal budget no workspace is listed empty: 1025 detached workspaces of one terminal each, the first
    /// with a second tab, use the budget up at the 1023rd, and the 1024th (inside the wire's workspace cut) is left out.
    #[test]
    fn truncation_never_leaves_an_empty_workspace() {
        let mut m = Model::new(Vec::new());
        for n in 1..=MAX_OVERVIEW_TERMINALS + 1 {
            let w = WindowId::from(u64::try_from(n).expect("small"));
            let (ws, _) = m
                .attach_window_to_new(w, None, witty_core::Launch::default())
                .expect("attached");
            if n == 1 {
                m.new_tab(ws, None);
            }
            m.detach_window(w, UnixSeconds(42));
        }
        assert_eq!(m.workspaces().count(), MAX_OVERVIEW_TERMINALS + 1);
        let v = build(&m);
        assert!(v.truncated);
        assert_eq!(terminal_ids(&v).len(), MAX_OVERVIEW_TERMINALS);
        // The budget runs out at the 1023rd workspace: it and the 1022 before it are listed, the 1024th is not.
        assert_eq!(v.workspaces.len(), MAX_OVERVIEW_TERMINALS - 1);
        let listed: Vec<u64> = v.workspaces.iter().map(|w| w.id.0).collect();
        let first: Vec<u64> = m
            .workspaces()
            .take(MAX_OVERVIEW_TERMINALS - 1)
            .map(|w| w.id.get())
            .collect();
        assert_eq!(listed, first, "the first 1023 workspaces, in id order");
        assert!(
            v.workspaces.iter().all(|w| !w.tabs.is_empty()),
            "every listed workspace has a tab"
        );
        read_back(&v);
    }

    #[test]
    fn view_carries_status_attention_and_looking() {
        let mut m = Model::new(Vec::new());
        let (ws, _) = m.attach_window(WindowId::from(1)).unwrap();
        let a = active(&m, ws);
        m.split(ws, a, SplitDir::Right, None);
        let b = active(&m, ws);
        m.set_title(a, "vim".into());
        m.set_cwd(b, "/srv/www".into());
        m.set_attention(a, Attention::Watched);
        m.set_attention(b, Attention::Muted);
        let mut board = board_for(&m);
        let blocked = StatusInput::Report(StatusReport {
            state: ReportState::Blocked,
            id: None,
            app: None,
            title: None,
            msg: Some("approve?".into()),
        });
        board.apply(a, blocked, Duration::ZERO);
        let inputs = ViewInputs { status: &board };
        let mut desktop = DesktopServicesView::default();
        desktop.checked = true;
        desktop.tray_host = true;
        let v = overview_view(&m, &inputs, &|t| t == b, &|t| t == a, desktop, None);

        let tab = &v.workspaces[0].tabs[0];
        assert_eq!(tab.status, StatusView::NeedsYou);
        // The focused pane names the tab, as in the workspace view.
        assert_eq!(tab.title, "www");
        let (ta, tb) = (&tab.terminals[0], &tab.terminals[1]);
        assert_eq!(ta.view.id, a.into());
        assert_eq!(ta.view.status, StatusView::NeedsYou);
        assert_eq!(ta.view.status_msg.as_deref(), Some("approve?"));
        assert_eq!(ta.title, "vim");
        assert_eq!(ta.attention, AttentionView::Watched);
        assert!(!ta.looking);
        assert!(ta.busy);
        assert_eq!(tb.view.status, StatusView::Idle);
        assert_eq!(tb.title, "www");
        assert_eq!(tb.cwd.as_deref(), Some("/srv/www"));
        assert_eq!(tb.attention, AttentionView::Muted);
        assert!(tb.looking);
        assert!(!tb.busy);
        assert!(v.desktop.checked && v.desktop.tray_host && !v.desktop.notification_service);
    }

    #[test]
    fn scratch_terminal_is_listed_separately() {
        let mut m = Model::new(Vec::new());
        let (ws, _) = m.attach_window(WindowId::from(1)).unwrap();
        let first = active(&m, ws);
        m.toggle_scratch(ws, None);
        let scratch = m
            .workspace(ws)
            .and_then(|wk| wk.scratch)
            .expect("scratch")
            .terminal;
        let board = board_for(&m);
        let v = view(&m, &board, &|_| false);

        let w = &v.workspaces[0];
        let in_tabs: Vec<u64> = w
            .tabs
            .iter()
            .flat_map(|t| t.terminals.iter().map(|t| t.view.id.0))
            .collect();
        assert_eq!(in_tabs, [first.get()], "the scratch is in no tab");
        let s = w.scratch_terminal.as_ref().expect("scratch listed");
        assert_eq!(s.view.id, scratch.into());
        assert_eq!(s.title, "terminal");
    }
}
