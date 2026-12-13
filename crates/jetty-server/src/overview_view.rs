//! The Overview: every workspace, shown or detached, with its tabs and
//! terminals, as subscribed windows, empty windows and the tray see it, and the
//! terminals the keeper holds for an older build's server.

use jetty_core::{Model, Tab, TerminalId, Workspace};
use jetty_protocol::{
    AttentionView, DesktopServicesView, MAX_OVERVIEW_TERMINALS, MAX_WORKSPACES, OlderTerminalView,
    OverviewTab, OverviewTerminal, OverviewView, OverviewWorkspace, WireName, WirePath, WireText,
    WireVec,
};

use crate::OlderTerminal;

use crate::view::{ViewInputs, tab_title, terminal_cwd, terminal_title, terminal_view};

/// Per-terminal answers the Overview needs from the router.
struct Facts<'a> {
    inputs: &'a ViewInputs<'a>,
    looking: &'a dyn Fn(TerminalId) -> bool,
    busy: &'a dyn Fn(TerminalId) -> bool,
}

/// What is left of the Overview's caps as it is built, and whether anything did not fit.
struct Room {
    workspaces: usize,
    tabs: usize,
    terminals: usize,
    cut: bool,
}

impl Room {
    /// Takes one from `left`; `false`, marking the view cut, when none is left.
    fn take(left: &mut usize, cut: &mut bool) -> bool {
        if *left == 0 {
            *cut = true;
            return false;
        }
        *left -= 1;
        true
    }

    /// Room for one more workspace: a workspace slot, and a terminal left for it to show.
    fn workspace(&mut self) -> bool {
        if self.terminals == 0 {
            self.cut = true;
            return false;
        }
        Self::take(&mut self.workspaces, &mut self.cut)
    }

    /// Room for one more tab: a tab slot, and a terminal left for it to show.
    fn tab(&mut self) -> bool {
        if self.terminals == 0 {
            self.cut = true;
            return false;
        }
        Self::take(&mut self.tabs, &mut self.cut)
    }

    fn terminal(&mut self) -> bool {
        Self::take(&mut self.terminals, &mut self.cut)
    }
}

/// The Overview of `model` now, workspaces in id order. `looking` says whether someone is
/// looking at a terminal (`Router::looking`), `busy` whether a program, not the shell, owns its foreground;
/// `desktop` is what the tray helper last reported, `older` what the keeper holds for an older build's server, in its
/// order. Titles and command lines are cut and over-long folders left out by the capped wire types. The view stops, in
/// build order, at [`MAX_WORKSPACES`] workspaces or [`MAX_OVERVIEW_TERMINALS`] tabs or terminals (#123), and lists at
/// most [`MAX_OVERVIEW_TERMINALS`] older terminals: `truncated` is `true` when anything was left out.
pub(crate) fn overview_view(
    model: &Model,
    inputs: &ViewInputs<'_>,
    looking: &dyn Fn(TerminalId) -> bool,
    busy: &dyn Fn(TerminalId) -> bool,
    desktop: DesktopServicesView,
    older: &[OlderTerminal],
) -> OverviewView {
    let facts = Facts {
        inputs,
        looking,
        busy,
    };
    let mut room = Room {
        workspaces: MAX_WORKSPACES,
        tabs: MAX_OVERVIEW_TERMINALS,
        terminals: MAX_OVERVIEW_TERMINALS,
        cut: false,
    };
    let mut workspaces = Vec::new();
    for wk in model.workspaces() {
        if !room.workspace() {
            break;
        }
        workspaces.push(workspace(wk, model, &facts, &mut room));
    }
    let older_cut = older.len() > MAX_OVERVIEW_TERMINALS;
    OverviewView {
        workspaces: WireVec::cut(workspaces),
        desktop,
        truncated: room.cut || older_cut,
        older: WireVec::cut(
            older
                .iter()
                .take(MAX_OVERVIEW_TERMINALS)
                .map(|t| OlderTerminalView {
                    pid: t.pid,
                    command: WireText::cut(t.command.as_str()),
                })
                .collect(),
        ),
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
        if !room.tab() {
            break;
        }
        tabs.push(tab_of(tab, model, facts, room));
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

fn tab_of(tab: &Tab, model: &Model, facts: &Facts<'_>, room: &mut Room) -> OverviewTab {
    let mut terminals = Vec::new();
    for t in tab.layout.terminals() {
        if !room.terminal() {
            break;
        }
        terminals.push(terminal(t, model, facts));
    }
    OverviewTab {
        id: tab.id.into(),
        title: WireName::cut(tab_title(tab, model, facts.inputs)),
        status: facts.inputs.status.tab_status(tab).into(),
        terminals: WireVec::cut(terminals),
    }
}

fn terminal(t: TerminalId, model: &Model, facts: &Facts<'_>) -> OverviewTerminal {
    let inputs = facts.inputs;
    OverviewTerminal {
        view: terminal_view(t, model, inputs.status),
        title: WireName::cut(terminal_title(t, model, inputs)),
        cwd: terminal_cwd(t, model, inputs.cwd_of).and_then(WirePath::new),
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

    use jetty_core::{
        Attention, ReportState, SplitDir, StatusInput, StatusReport, StatusThresholds, UnixSeconds,
        WindowId,
    };
    use jetty_protocol::{AttentionView, MAX_OVERVIEW_TERMINALS, StatusView};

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
        let inputs = ViewInputs {
            cwd_of: &|_| None,
            status: board,
        };
        let v = overview_view(
            m,
            &inputs,
            looking,
            &|_| false,
            DesktopServicesView::default(),
            &[],
        );
        assert!(!v.truncated, "under the caps nothing is cut");
        v
    }

    fn active(m: &Model, ws: jetty_core::WorkspaceId) -> TerminalId {
        let wk = m.workspace(ws).expect("workspace");
        wk.tabs[wk.active_tab].focused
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
            assert_eq!(terms, [model_tab.focused.get()]);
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
        let msg = jetty_protocol::ServerMsg::Overview(v.clone());
        let mut frame = Vec::new();
        jetty_protocol::write_msg(&mut frame, &msg).expect("written");
        let got: jetty_protocol::ServerMsg = jetty_protocol::FrameReader::new(frame.as_slice())
            .read_msg()
            .expect("decoded")
            .expect("one frame");
        assert_eq!(jetty_protocol::validate_server_msg(&got), Ok(()));
        assert_eq!(got, msg);
    }

    /// A model at the Overview's terminal cap: one workspace shown with one terminal, the rest in a second one,
    /// detached, one tab each. Returns the model and the two workspaces.
    fn at_the_cap() -> (Model, jetty_core::WorkspaceId, jetty_core::WorkspaceId) {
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
        let inputs = ViewInputs {
            cwd_of: &|_| None,
            status: &board,
        };
        overview_view(
            m,
            &inputs,
            &|_| false,
            &|_| false,
            DesktopServicesView::default(),
            &[],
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
            .attach_window_to_new(WindowId::from(3), None, jetty_core::Launch::default())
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
        let last = wk.tabs.last().expect("tab").focused;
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
        let inputs = ViewInputs {
            cwd_of: &|_| None,
            status: &board,
        };
        let mut desktop = DesktopServicesView::default();
        desktop.checked = true;
        desktop.tray_host = true;
        let v = overview_view(&m, &inputs, &|t| t == b, &|t| t == a, desktop, &[]);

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

    /// The keeper's older terminals, in its order, each with its command line cut to the wire's cap; past the
    /// Overview's terminal cap the rest are left out and the view says it was cut.
    #[test]
    fn older_terminals_are_listed_in_the_keepers_order_and_cut_at_the_cap() {
        let m = Model::new(Vec::new());
        let board = board_for(&m);
        let inputs = ViewInputs {
            cwd_of: &|_| None,
            status: &board,
        };
        let older = |pid: u32, command: String| crate::OlderTerminal {
            server: 900,
            terminal: TerminalId::from(u64::from(pid)),
            pid,
            command,
        };
        let long = "x".repeat(jetty_protocol::MAX_COMMAND + 10);
        let listed = [older(9, "vim a".to_owned()), older(3, long)];
        let build = |older: &[crate::OlderTerminal]| {
            overview_view(
                &m,
                &inputs,
                &|_| false,
                &|_| false,
                DesktopServicesView::default(),
                older,
            )
        };
        let v = build(&listed);
        assert!(!v.truncated);
        let pids: Vec<u32> = v.older.iter().map(|t| t.pid).collect();
        assert_eq!(pids, [9, 3], "the keeper's order");
        assert_eq!(v.older[0].command, "vim a");
        assert_eq!(v.older[1].command.len(), jetty_protocol::MAX_COMMAND);
        read_back(&v);

        let many: Vec<crate::OlderTerminal> = (0..=MAX_OVERVIEW_TERMINALS)
            .map(|n| older(u32::try_from(n).expect("small"), String::new()))
            .collect();
        let v = build(&many);
        assert!(v.truncated, "one over the cap is cut");
        assert_eq!(v.older.len(), MAX_OVERVIEW_TERMINALS);
        assert_eq!(
            v.older.last().map(|t| t.pid),
            Some(1023),
            "the last one is left out"
        );
        read_back(&v);
    }
}
