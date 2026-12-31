//! Views caused by terminal output, at a fake `now`: a burst costs one view now and one at the interval's end; a
//! command, a `Sync` or a window leaving in between leaves no stale view behind.

use std::time::Duration;

use witty_core::{TerminalId, WindowId};
use witty_protocol::{AttachTo, ClientMsg, ServerMsg};

use crate::ServerConfig;
use crate::router::Moment;
use crate::router::test_support::RouterHarness;

/// The window every test drives.
const W: u64 = 1;

/// The pacing interval, in milliseconds (`Intervals::view_pace`).
const PACE: u64 = 16;

fn at(ms: u64) -> Moment {
    RouterHarness::at(ms)
}

/// Window [`W`] with two tabs, the second active, its view sent at `at(0)`: returns the harness, the second tab's
/// terminal (shown and focused) and the first tab's. What the window was sent so far is taken.
fn two_tabs() -> (RouterHarness, TerminalId, TerminalId) {
    two_tabs_of(ServerConfig::for_tests())
}

/// [`two_tabs`] with server config `cfg`.
fn two_tabs_of(cfg: ServerConfig) -> (RouterHarness, TerminalId, TerminalId) {
    let mut h = RouterHarness::new(cfg);
    assert_eq!(h.r.intervals.view_pace, Duration::from_millis(PACE));
    h.attach(W, AttachTo::Default);
    let first = h.r.connections.terms_of(WindowId::from(W))[0];
    h.from(W, ClientMsg::NewTab { cwd_from: None }, at(0));
    let shown = h.r.connections.terms_of(WindowId::from(W))[1];
    let _ = h.sent(W);
    (h, shown, first)
}

/// Terminal `t`'s program sets its title to `text`; the router's turn runs at `at(ms)`.
fn retitle(h: &mut RouterHarness, t: TerminalId, text: &str, ms: u64) {
    h.terminal(t)
        .output(format!("\x1b]2;{text}\x07").as_bytes());
    h.tick(at(ms));
}

/// For each workspace view among `sent`, in order, the title of the tab `t` is focused in (`None` without one).
fn titles(sent: &[ServerMsg], t: TerminalId) -> Vec<Option<String>> {
    let t = witty_protocol::TerminalId::from(t.get());
    sent.iter()
        .filter_map(|m| match m {
            ServerMsg::Workspace(v) => Some(
                v.tabs
                    .iter()
                    .find(|tab| tab.focused().expect("terminal tab") == t)
                    .map(|tab| tab.title.as_str().to_owned()),
            ),
            _ => None,
        })
        .collect()
}

/// How many workspace views are among `sent`.
fn view_count(sent: &[ServerMsg]) -> usize {
    sent.iter()
        .filter(|m| matches!(m, ServerMsg::Workspace(_)))
        .count()
}

/// Titles `a`, `b`, `c` in three turns: `a` goes at once, `b` and `c` wait, and only `c` goes at the interval's end,
/// which the router wakes for with no further event.
#[test]
fn a_title_burst_sends_one_view_now_and_the_last_at_the_interval_end() {
    let (mut h, t, _) = two_tabs();

    retitle(&mut h, t, "a", 1);
    assert_eq!(
        titles(&h.sent(W), t),
        [Some("a".to_owned())],
        "the first title"
    );

    retitle(&mut h, t, "b", 2);
    retitle(&mut h, t, "c", 3);
    assert_eq!(view_count(&h.sent(W)), 0, "views inside the interval");
    // Publish the Overview at once, so only the window's view still waits: its deadline alone wakes the router.
    h.r.overview.mark_stale();
    h.tick(at(4));
    assert_eq!(h.r.overview.deadline(), None, "the Overview still waits");
    assert_eq!(
        h.r.next_wake(h.next_poll),
        at(1 + PACE).at,
        "the router does not wake for the last title"
    );

    h.tick(at(1 + PACE - 1));
    assert_eq!(
        view_count(&h.sent(W)),
        0,
        "a view before the interval ended"
    );

    h.tick(at(1 + PACE));
    assert_eq!(
        titles(&h.sent(W), t),
        [Some("c".to_owned())],
        "the interval's end"
    );
}

/// One title change, the first after a quiet interval, goes in its own turn, and nothing follows at the interval's
/// end.
#[test]
fn a_single_title_change_still_goes_at_once() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(W, AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(W))[0];
    let _ = h.sent(W);

    retitle(&mut h, t, "once", 1);
    assert_eq!(titles(&h.sent(W), t), [Some("once".to_owned())]);

    h.tick(at(1 + PACE));
    assert_eq!(
        view_count(&h.sent(W)),
        0,
        "a duplicate at the interval's end"
    );
}

/// A tab switch while a title waits sends one view, with the latest title; nothing is left for the interval's end.
#[test]
fn a_command_during_a_pending_view_sends_one_view_with_the_latest_titles() {
    let (mut h, t, _) = two_tabs();
    retitle(&mut h, t, "a", 1);
    retitle(&mut h, t, "b", 2);
    let _ = h.sent(W);

    let ws =
        h.r.connections
            .workspace_of(WindowId::from(W))
            .expect("a workspace");
    let tab = h.r.model.workspace(ws).expect("its model").tabs[0].id;
    h.from(W, ClientMsg::SelectTab { tab: tab.into() }, at(5));
    let sent = h.sent(W);
    assert_eq!(view_count(&sent), 1, "views for the tab switch");
    assert_eq!(
        titles(&sent, t),
        [Some("b".to_owned())],
        "the view's title of the retitled tab"
    );
    let active: Vec<u32> = sent
        .iter()
        .filter_map(|m| match m {
            ServerMsg::Workspace(v) => Some(v.active_tab),
            _ => None,
        })
        .collect();
    assert_eq!(active, [0], "the switch's view shows the first tab");

    h.tick(at(1 + PACE));
    assert_eq!(
        view_count(&h.sent(W)),
        0,
        "a stale view at the interval's end"
    );
}

/// A window that detaches while a title waits is skipped at the interval's end, and leaves nothing pending.
#[test]
fn a_window_that_leaves_while_pending_is_skipped() {
    let (mut h, t, _) = two_tabs();
    retitle(&mut h, t, "a", 1);
    retitle(&mut h, t, "b", 2);

    h.from(W, ClientMsg::Detach, at(5));
    let _ = h.sent(W);
    assert_eq!(
        h.r.view_pace.deadline(),
        None,
        "a pending view outlived its window"
    );

    h.tick(at(1 + PACE));
    assert_eq!(view_count(&h.sent(W)), 0, "a view after the window left");
}

/// A window closed on purpose (its workspace ended) while a title waits: its pending view is dropped with it, so the
/// router has nothing to wake for and the interval's end sends nothing.
#[test]
fn a_window_closed_while_pending_is_forgotten() {
    let (mut h, t, _) = two_tabs();
    retitle(&mut h, t, "a", 1);
    retitle(&mut h, t, "b", 2);
    let ws =
        h.r.connections
            .workspace_of(WindowId::from(W))
            .expect("a workspace");

    h.from(
        W,
        ClientMsg::EndWorkspace {
            workspace: ws.into(),
        },
        at(5),
    );
    assert!(
        h.sent(W)
            .iter()
            .any(|m| matches!(m, ServerMsg::WindowClosed)),
        "the window was not closed"
    );
    assert_eq!(
        h.r.view_pace.deadline(),
        None,
        "a pending view outlived its closed window"
    );

    h.tick(at(1 + PACE));
    assert_eq!(view_count(&h.sent(W)), 0, "a view after the window closed");
}

/// A window let go for overflowing its queue while a title waits: its pending view is dropped with it, so the
/// router has nothing to wake for and the interval's end sends nothing.
#[test]
fn a_window_dropped_for_overflow_while_pending_is_forgotten() {
    let mut cfg = ServerConfig::for_tests();
    cfg.queue_budget.msgs = 32;
    let (mut h, t, _) = two_tabs_of(cfg);
    retitle(&mut h, t, "a", 1);
    retitle(&mut h, t, "b", 2);
    let _ = h.sent(W);

    // Twice the budget: the queue refuses once it is over it, and the turn's detach point lets the window go.
    for _ in 0..64 {
        h.r.connections
            .send(WindowId::from(W), ServerMsg::notice("filler"));
    }
    h.tick(at(5));
    assert!(
        h.r.connections.any(WindowId::from(W)).is_none(),
        "the window was not let go"
    );
    assert_eq!(
        h.r.view_pace.deadline(),
        None,
        "a pending view outlived its dropped window"
    );

    h.tick(at(1 + PACE));
    assert_eq!(
        view_count(&h.sent(W)),
        0,
        "a view after the window was dropped"
    );
}

/// A split while the other tab's title waits sends one view, with that latest title; nothing is left for the
/// interval's end.
#[test]
fn a_split_during_a_pending_view_sends_one_view_with_the_latest_titles() {
    let (mut h, t, first) = two_tabs();
    retitle(&mut h, first, "a", 1);
    assert_eq!(
        titles(&h.sent(W), first),
        [Some("a".to_owned())],
        "the first title"
    );
    retitle(&mut h, first, "b", 2);
    assert_eq!(view_count(&h.sent(W)), 0, "the second title waits");

    h.from(
        W,
        ClientMsg::Split {
            term: witty_protocol::TerminalId::from(t.get()),
            dir: witty_protocol::SplitDir::Right,
        },
        at(5),
    );
    let sent = h.sent(W);
    assert_eq!(view_count(&sent), 1, "views for the split");
    assert_eq!(
        titles(&sent, first),
        [Some("b".to_owned())],
        "the split's view of the retitled tab"
    );

    h.tick(at(1 + PACE));
    assert_eq!(
        view_count(&h.sent(W)),
        0,
        "a stale view at the interval's end"
    );
}

/// A window that switches to another workspace while a title of its old one waits gets that switch's view, and no
/// view of either workspace at the interval's end, even as the old workspace's terminal goes on retitling.
#[test]
fn a_window_that_switches_workspace_while_pending_gets_no_stale_view() {
    let (mut h, t, _) = two_tabs();
    retitle(&mut h, t, "a", 1);
    retitle(&mut h, t, "b", 2);
    let before = h.r.connections.workspace_of(WindowId::from(W));

    h.from(
        W,
        ClientMsg::SwitchWorkspace {
            to: AttachTo::NewWorkspace {
                cwd_from: None,
                name: None,
            },
            launch: None,
        },
        at(5),
    );
    assert_ne!(
        h.r.connections.workspace_of(WindowId::from(W)),
        before,
        "the window did not switch"
    );
    let sent = h.sent(W);
    assert_eq!(view_count(&sent), 1, "views for the switch");
    assert_eq!(
        titles(&sent, t),
        [None],
        "the switch's view shows the old workspace"
    );

    retitle(&mut h, t, "c", 6);
    h.tick(at(1 + PACE));
    h.tick(at(6 + PACE));
    assert_eq!(view_count(&h.sent(W)), 0, "a stale view after the switch");
}

/// The terminal whose title waits exits: its tab closes at once, and nothing is left for the interval's end.
#[test]
fn a_terminal_that_exits_while_pending_leaves_no_stale_view() {
    let (mut h, t, _) = two_tabs();
    retitle(&mut h, t, "a", 1);
    retitle(&mut h, t, "b", 2);
    let _ = h.sent(W);

    h.terminal(t).exit(Some(0));
    h.tick(at(5));
    let sent = h.sent(W);
    assert_eq!(view_count(&sent), 1, "views for the exit");
    assert_eq!(
        titles(&sent, t),
        [None],
        "the exited terminal's tab is still shown"
    );

    h.tick(at(1 + PACE));
    assert_eq!(
        view_count(&h.sent(W)),
        0,
        "a stale view at the interval's end"
    );
}

/// A `Sync` while a title waits: the view with the latest title is queued before `Synced`, and none follows at the
/// interval's end.
#[test]
fn sync_flushes_a_pending_view_before_its_answer() {
    let (mut h, t, _) = two_tabs();
    retitle(&mut h, t, "a", 1);
    retitle(&mut h, t, "b", 2);
    let _ = h.sent(W);

    h.from(W, ClientMsg::Sync { id: 7 }, at(5));
    let sent = h.sent(W);
    let view = sent
        .iter()
        .position(|m| matches!(m, ServerMsg::Workspace(_)))
        .expect("the pending view was not flushed");
    let synced = sent
        .iter()
        .position(|m| matches!(m, ServerMsg::Synced { id: 7 }))
        .expect("no Synced");
    assert!(view < synced, "Synced before the view: {sent:?}");
    assert_eq!(
        titles(&sent, t),
        [Some("b".to_owned())],
        "the flushed title"
    );

    h.tick(at(1 + PACE));
    assert_eq!(
        view_count(&h.sent(W)),
        0,
        "a stale view at the interval's end"
    );
}

/// A tab named after its folder (no title, no OSC 7): while its window's view waits, a burst of status reports reads
/// no folder; the view at the interval's end carries the last status.
#[test]
fn a_pending_window_reads_no_folder_per_event() {
    let (mut h, t, _) = two_tabs();
    let program = h.terminal(t);
    program.set_cwd(Some("/home/user/project".to_owned()));
    h.r.poll_busy_all();
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    program.set_foreground(Some(shell + 1));
    let report = |h: &mut RouterHarness, state: &str, ms: u64| {
        h.terminal(t)
            .output(format!("\x1b]7501;state={state}\x1b\\").as_bytes());
        h.tick(at(ms));
    };
    report(&mut h, "working", 1);
    report(&mut h, "blocked", 2);
    let _ = h.sent(W);

    let reads = program.cwd_reads();
    for ms in 3..10 {
        report(&mut h, if ms % 2 == 0 { "blocked" } else { "working" }, ms);
    }
    assert_eq!(
        program.cwd_reads(),
        reads,
        "folders read while the view waited"
    );
    assert_eq!(view_count(&h.sent(W)), 0, "views inside the interval");

    h.tick(at(1 + PACE));
    let sent = h.sent(W);
    assert_eq!(
        titles(&sent, t),
        [Some("project".to_owned())],
        "the flushed view"
    );
    let shown = witty_protocol::TerminalId::from(t.get());
    let tab_status = sent.iter().find_map(|m| match m {
        ServerMsg::Workspace(v) => v
            .tabs
            .iter()
            .find(|tab| tab.focused().expect("terminal tab") == shown)
            .map(|tab| tab.status),
        _ => None,
    });
    assert_eq!(
        tab_status,
        Some(witty_protocol::StatusView::Working),
        "the last report's status"
    );
}

/// A tab named after its folder, whose program reports Working and whose shell then marks a command and the next
/// prompt (which drops the report), in a loop: while its window's view waits, the shell marks send no view and
/// read no folder; the view at the interval's end carries the last state.
#[test]
fn shell_marks_while_pending_send_no_view_and_read_no_folder() {
    let (mut h, t, _) = two_tabs();
    let program = h.terminal(t);
    program.set_cwd(Some("/home/user/project".to_owned()));
    h.r.poll_busy_all();
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    program.set_foreground(Some(shell + 1));
    // Odd turns: the program reports Working; even turns: the shell marks a command start and the next prompt.
    let output = |h: &mut RouterHarness, ms: u64| {
        let osc: &[u8] = if ms % 2 == 1 {
            b"\x1b]7501;state=working\x1b\\"
        } else {
            b"\x1b]133;C\x07\x1b]133;A\x07"
        };
        h.terminal(t).output(osc);
        h.tick(at(ms));
    };
    output(&mut h, 1);
    output(&mut h, 2);
    let _ = h.sent(W);

    let reads = program.cwd_reads();
    for ms in 3..11 {
        output(&mut h, ms);
    }
    assert_eq!(view_count(&h.sent(W)), 0, "views inside the interval");
    assert_eq!(
        program.cwd_reads(),
        reads,
        "folders read while the view waited"
    );

    h.tick(at(1 + PACE));
    let sent = h.sent(W);
    assert_eq!(
        titles(&sent, t),
        [Some("project".to_owned())],
        "the interval's end"
    );
    let shown = witty_protocol::TerminalId::from(t.get());
    let tab_status = sent.iter().find_map(|m| match m {
        ServerMsg::Workspace(v) => v
            .tabs
            .iter()
            .find(|tab| tab.focused().expect("terminal tab") == shown)
            .map(|tab| tab.status),
        _ => None,
    });
    assert_eq!(
        tab_status,
        Some(witty_protocol::StatusView::Idle),
        "the last prompt's status"
    );
}

mod context;
mod overview;

/// The first pane's title names the tab, so it goes at once though another pane has focus. The other pane's, which only
/// the tab's tooltip shows, waits for the poll however often it changes.
#[test]
fn the_first_panes_title_goes_at_once_and_another_panes_with_the_poll() {
    let (mut h, first, _) = two_tabs();
    let split = ClientMsg::Split {
        term: first.into(),
        dir: witty_protocol::SplitDir::Right,
    };
    h.from(W, split, at(100));
    let terms = h.r.connections.terms_of(WindowId::from(W));
    let second = *terms.last().expect("the new pane");
    assert_ne!(first, second);
    h.tick(at(200));
    let _ = h.sent(W);
    let last = |h: &mut RouterHarness| {
        let mut views = h.sent(W).into_iter().filter_map(|m| match m {
            ServerMsg::Workspace(v) => Some(v),
            _ => None,
        });
        views.next_back().expect("a view")
    };
    let pane = |v: &witty_protocol::WorkspaceView, t: TerminalId| {
        let term = v.terminals.iter().find(|v| v.id == t.into());
        term.expect("listed").title.to_string()
    };
    retitle(&mut h, first, "build", 300);
    let v = last(&mut h);
    assert_eq!(v.tabs[1].focused(), Some(second.into()));
    assert_eq!(v.tabs[1].title, "build");
    for i in 0..5 {
        retitle(&mut h, second, &format!("logs {i}"), 400 + 20 * i);
    }
    assert_eq!(view_count(&h.sent(W)), 0, "before the poll");
    let mut poll = h.r.now;
    poll.at = h.next_poll;
    h.tick(poll);
    let v = last(&mut h);
    assert_eq!(v.tabs[1].title, "build");
    assert_eq!([pane(&v, first), pane(&v, second)], ["build", "logs 4"]);
}
