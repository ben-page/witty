//! The scrolls and resizes of one terminal from two windows, in every order their sessions may run them: a scroll of the
//! window that lost the terminal never undoes one of the window that has it, and of two resizes the one the router
//! received last stands.

use witty_core::{TerminalId, WindowId, WorkspaceId};
use witty_protocol::{AttachTo, ClientMsg, WorkspaceTarget};

use super::RouterMsg;
use super::test_support::{LIVENESS, RouterHarness, config};
use crate::term_op::{Ready, TermOp};

const NEW: AttachTo = AttachTo::NewWorkspace {
    cwd_from: None,
    name: None,
};

/// Two windows, each with a workspace of its own. Window 1's has two tabs, so it stays when one leaves, and terminal
/// `t`, in its first, has more lines than it shows.
struct Two {
    h: RouterHarness,
    t: TerminalId,
}

impl Two {
    fn new() -> Self {
        let mut h = RouterHarness::new(config());
        h.attach(1, NEW);
        h.attach(2, NEW);
        let t = h.r.connections.terms_of(WindowId::from(1))[0];
        let mut two = Self { h, t };
        two.from(1, ClientMsg::NewTab { cwd_from: None });
        let lines: Vec<u8> = (0..60)
            .flat_map(|n| format!("line {n}\r\n").into_bytes())
            .collect();
        two.h.terminal(t).output(&lines);
        two
    }

    fn from(&mut self, w: u64, msg: ClientMsg) {
        let now = self.h.r.now;
        self.h.from(w, msg, now);
    }

    fn workspace_of(&self, w: u64) -> WorkspaceId {
        let shown = self.h.r.connections.workspace_of(WindowId::from(w));
        shown.expect("the window shows a workspace")
    }

    fn has(&self, w: u64) -> bool {
        self.h
            .r
            .connections
            .terms_of(WindowId::from(w))
            .contains(&self.t)
    }

    /// The tab of `t`.
    fn tab(&self) -> witty_protocol::TabId {
        let mut tabs = self.h.r.model.workspaces().flat_map(|wk| &wk.tabs);
        let tab = tabs.find(|tab| tab.terminals().contains(&self.t));
        tab.expect("a tab holds the terminal").id.into()
    }

    /// Window `from` drops `t`'s tab outside itself, and window `to` claims it.
    fn drag(&mut self, from: u64, to: u64) {
        let tab = self.tab();
        self.from(from, ClientMsg::DropTabOutside { tab });
        self.from(to, ClientMsg::ClaimDroppedTab { tab, index: None });
        assert!(self.has(to) && !self.has(from), "the tab did not move");
    }

    /// Window `w` asks for `t` to be `size`: the op its session is handed.
    fn resize(&mut self, w: u64, size: (u16, u16)) -> TermOp {
        self.op(
            w,
            ClientMsg::Resize {
                term: self.t.into(),
                cols: size.0,
                rows: size.1,
                cell_px: None,
            },
        )
    }

    /// Window `w` asks for `t` to show the screen `offset` rows back.
    fn scroll(&mut self, w: u64, offset: u32) -> TermOp {
        self.op(
            w,
            ClientMsg::ScrollToOffset {
                term: self.t.into(),
                offset,
            },
        )
    }

    fn op(&mut self, w: u64, msg: ClientMsg) -> TermOp {
        self.from(w, msg);
        let mut ops = self.h.ops(w);
        assert_eq!(ops.len(), 1, "window {w}'s session is handed one op");
        ops.remove(0)
    }

    fn size(&self) -> (u16, u16) {
        self.h.terminal(self.t).shared().with(|s| s.size())
    }

    fn offset(&self) -> u32 {
        self.h
            .terminal(self.t)
            .shared()
            .with(|s| s.viewport_offset())
    }
}

/// Has `op`'s turn come, as its session does: the answer, and the act if it is to run, under one hold of the lock.
fn run(op: &TermOp) -> Ready {
    let io = op.handle().expect("the terminal runs");
    let mut state = op.state().try_lock_for(LIVENESS).expect("nobody holds it");
    let ready = op.ready();
    if ready == Ready::Run {
        op.run(&*io, &mut state);
    }
    ready
}

/// Takes `t` from window 1 to another, which is returned.
type Take = fn(&mut Two) -> u64;

const TAKES: [(&str, Take); 5] = [
    ("a tab dragged to another window", |two| {
        two.drag(1, 2);
        2
    }),
    ("Move Tab to Workspace", |two| {
        let (tab, to) = (two.tab(), two.workspace_of(2));
        let to = WorkspaceTarget::Existing(to.into());
        two.from(1, ClientMsg::MoveTabToWorkspace { tab, to });
        2
    }),
    ("window 1 switches away, then window 2 to it", |two| {
        let ws = two.workspace_of(1);
        let switch = |to| ClientMsg::SwitchWorkspace { to, launch: None };
        two.from(1, switch(NEW));
        two.from(2, switch(AttachTo::Workspace(ws.into())));
        2
    }),
    ("window 2 swaps workspaces with window 1", |two| {
        let to = AttachTo::Workspace(two.workspace_of(1).into());
        two.from(2, ClientMsg::SwitchWorkspace { to, launch: None });
        2
    }),
    ("window 1 closes, then window 3 attaches", |two| {
        let ws = two.workspace_of(1);
        let now = two.h.r.now;
        two.h.msg(RouterMsg::ClientGone(WindowId::from(1)), now);
        two.h.attach(3, AttachTo::Workspace(ws.into()));
        3
    }),
];

#[test]
fn a_late_resize_from_the_old_window_is_dropped() {
    for (how, take) in TAKES {
        let mut two = Two::new();
        let late = two.resize(1, (100, 40));
        let new = take(&mut two);
        assert!(two.has(new) && !two.has(1), "{how}");
        let current = two.resize(new, (120, 50));
        let ran = (run(&current), run(&late));
        assert_eq!(two.size(), (120, 50), "{how}");
        assert_eq!(ran, (Ready::Run, Ready::Gone), "{how}");
    }
}

#[test]
fn a_late_scroll_from_the_old_window_is_dropped() {
    for (how, take) in TAKES {
        let mut two = Two::new();
        let late = two.scroll(1, 7);
        let new = take(&mut two);
        let current = two.scroll(new, 3);
        let ran = (run(&current), run(&late));
        assert_eq!(two.offset(), 3, "{how}");
        assert_eq!(ran, (Ready::Run, Ready::Gone), "{how}");
    }
}

/// Window 2 previews window 1's terminal. Of their two resizes, the one the router received last is the size left,
/// whichever session runs first.
#[test]
fn a_later_resize_wins_whatever_order_they_run_in() {
    // (who sends first, who runs first)
    for (sent_first, run_first) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
        let mut two = Two::new();
        two.from(2, ClientMsg::SubscribeOverview { on: true });
        let term = Some(two.t.into());
        two.from(2, ClientMsg::Preview { term });
        let size = |w| if w == 1 { (100, 40) } else { (60, 20) };
        let sent_last = 3 - sent_first;
        let earlier = two.resize(sent_first, size(sent_first));
        let later = two.resize(sent_last, size(sent_last));
        let ran = if run_first == sent_last {
            (run(&later), run(&earlier))
        } else {
            (run(&earlier), run(&later))
        };
        let how = format!("window {sent_first} sent first, window {run_first} ran first");
        let want = if run_first == sent_last {
            (Ready::Run, Ready::Gone)
        } else {
            (Ready::Run, Ready::Run)
        };
        assert_eq!(ran, want, "{how}");
        assert_eq!(two.size(), size(sent_last), "{how}");
    }
}

/// A window keeps in mind the size it last sent, so one still waiting when the tab comes back must apply.
#[test]
fn a_resize_survives_a_round_trip() {
    let mut two = Two::new();
    let sent = two.resize(1, (100, 40));
    two.drag(1, 2);
    two.drag(2, 1);
    assert_eq!(run(&sent), Ready::Run);
    assert_eq!(two.size(), (100, 40));

    // The other window sent a size while it had the tab, received after the first: it stands, whichever session is
    // late, until window 1 sizes the terminal again on the tab's return (`resize_after_return`).
    for late_first in [false, true] {
        let mut two = Two::new();
        let sent = two.resize(1, (100, 40));
        two.drag(1, 2);
        let late = two.resize(2, (120, 50));
        two.drag(2, 1);
        let ran = if late_first {
            (run(&late), run(&sent))
        } else {
            (run(&sent), run(&late))
        };
        let want = if late_first {
            (Ready::Run, Ready::Gone)
        } else {
            (Ready::Run, Ready::Run)
        };
        assert_eq!(ran, want, "late first: {late_first}");
        assert_eq!(two.size(), (120, 50), "late first: {late_first}");
        assert_eq!(run(&two.resize(1, (100, 40))), Ready::Run);
        assert_eq!(two.size(), (100, 40), "late first: {late_first}");
    }
}

/// Nobody has the terminal after its window detaches, so the last size it was sent is its own.
#[test]
fn a_detached_terminals_last_resize_applies() {
    let mut two = Two::new();
    let last = two.resize(1, (100, 40));
    let now = two.h.r.now;
    two.h.msg(RouterMsg::ClientGone(WindowId::from(1)), now);
    assert!(!two.has(1) && !two.has(2));
    assert_eq!(run(&last), Ready::Run);
    assert_eq!(two.size(), (100, 40));
}

/// Window 1 misses both absences. Its resize runs while the tab is away, or ran and is overwritten by window 2's,
/// received later. Either way each coalesced view tells it to size the terminal again.
#[test]
fn each_coalesced_round_trip_tells_the_window_to_resize_again() {
    for overwritten in [false, true] {
        let mut two = Two::new();
        let mut resize = two.resize(1, (100, 40));
        two.h.sent(1);
        for trip in 1..=2 {
            let apply = overwritten && trip == 1;
            if apply {
                assert_eq!(run(&resize), Ready::Run);
            }
            two.drag(1, 2);
            if apply {
                assert_eq!(run(&two.resize(2, (120, 50))), Ready::Run);
            } else {
                assert_eq!(
                    run(&resize),
                    Ready::Run,
                    "a resize runs while the tab is away"
                );
            }
            two.drag(2, 1);
            assert_eq!(two.size(), if apply { (120, 50) } else { (100, 40) });
            let mut views = two.h.sent(1).into_iter().filter_map(|msg| match msg {
                witty_protocol::ServerMsg::Workspace(view) => Some(view),
                _ => None,
            });
            assert_eq!(views.next().unwrap().resize_after_return, [two.t.into()]);
            assert!(views.next().is_none(), "a single coalesced view");
            resize = two.resize(1, (100, 40));
        }
        assert_eq!(run(&resize), Ready::Run);
        assert_eq!(two.size(), (100, 40));
    }
}
