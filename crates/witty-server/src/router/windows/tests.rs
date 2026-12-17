//! A dropped tab's claim window at a fake `now`: what a claim, a second
//! claim, the source leaving, or the window ending unclaimed leaves behind
//! once the deadline has passed. Moved from `tests/windows.rs`, where each
//! waited out the real window.

use std::time::Duration;

use witty_core::{AgentEvent, TabId, TerminalId, WindowId, WorkspaceId};
use witty_protocol::{AttachTo, ClientMsg, ClientPrefs, ServerMsg, WindowModeView, WireText};

use crate::router::status::running_tests::{START, prints};
use crate::router::test_support::{RouterHarness, config};
use crate::router::{Moment, RouterMsg};

fn w(n: u64) -> WindowId {
    WindowId::from(n)
}

/// `d` as the milliseconds [`RouterHarness::at`] takes.
fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("an interval in range")
}

/// Windows 1 to `windows`, each on a workspace of its own; window 1 with
/// two tabs. What they were sent so far is taken.
fn harness(windows: u64) -> RouterHarness {
    let mut h = RouterHarness::new(config());
    // The status and busy polls stay out of these turns.
    h.next_poll = RouterHarness::at(3_600_000).at;
    for n in 1..=windows {
        h.attach(n, AttachTo::Default);
    }
    h.from(
        1,
        ClientMsg::NewTab { cwd_from: None },
        RouterHarness::at(0),
    );
    for n in 1..=windows {
        let _ = h.sent(n);
    }
    h
}

/// The tabs of the workspace window `n` shows, in order.
fn tabs(h: &RouterHarness, n: u64) -> Vec<TabId> {
    tabs_of(h, h.r.connections.workspace_of(w(n)).expect("a window"))
}

/// The tabs of workspace `ws`, in order.
fn tabs_of(h: &RouterHarness, ws: WorkspaceId) -> Vec<TabId> {
    h.r.model
        .workspace(ws)
        .map_or_default(|wk| wk.tabs.iter().map(|t| t.id).collect())
}

/// The `Moment` at which a drop made at `at(0)` can no longer be claimed.
fn deadline(h: &RouterHarness) -> u64 {
    ms(h.r.intervals.drop_claim)
}

/// Window `from` drops `tab` outside itself at `at(0)`.
fn drop_tab(h: &mut RouterHarness, from: u64, tab: TabId) {
    h.from(
        from,
        ClientMsg::DropTabOutside { tab: tab.into() },
        RouterHarness::at(0),
    );
}

/// Window `by` claims `tab` at `now`.
fn claim(h: &mut RouterHarness, by: u64, tab: TabId, index: Option<u32>, now: Moment) {
    h.from(
        by,
        ClientMsg::ClaimDroppedTab {
            tab: tab.into(),
            index,
        },
        now,
    );
}

/// Whether `sent` holds an `OpenWindow` or a `TabDropOffered`.
fn opens_or_offers(sent: &[ServerMsg]) -> bool {
    sent.iter().any(|m| {
        matches!(
            m,
            ServerMsg::OpenWindow { .. } | ServerMsg::TabDropOffered { .. }
        )
    })
}

/// Turns at the claim window's end and well past it.
fn past_the_window(h: &mut RouterHarness) {
    let end = deadline(h);
    h.tick(RouterHarness::at(end));
    h.tick(RouterHarness::at(10 * end));
}

#[test]
fn claimed_drop_moves_the_tab_to_the_claiming_window() {
    let mut h = harness(2);
    let kept = tabs(&h, 1)[0];
    let tab = tabs(&h, 1)[1];
    let b_tab = tabs(&h, 2)[0];

    drop_tab(&mut h, 1, tab);
    assert!(
        h.sent(2)
            .contains(&ServerMsg::TabDropOffered { tab: tab.into() }),
        "window 2 was not offered the tab"
    );
    let to_source = h.sent(1);
    assert!(
        !to_source
            .iter()
            .any(|m| matches!(m, ServerMsg::TabDropOffered { .. })),
        "the source is offered its own tab: {to_source:?}"
    );
    let last_chance = RouterHarness::at(deadline(&h) - 1);
    claim(&mut h, 2, tab, Some(0), last_chance);
    assert_eq!(tabs(&h, 2), vec![tab, b_tab], "first");
    let ws = h.r.connections.workspace_of(w(2)).expect("a window");
    assert_eq!(
        h.r.model.workspace(ws).map(|wk| wk.active_tab),
        Some(0),
        "and active"
    );
    assert_eq!(tabs(&h, 1), vec![kept]);
    let term = h.r.connections.terms_of(w(2))[0];
    h.from(
        2,
        ClientMsg::Text {
            term: term.get().into(),
            text: witty_protocol::WireText::cut("claimed"),
        },
        last_chance,
    );
    assert_eq!(h.terminal(term).take_written(), b"claimed");

    let _ = h.sent(1);
    past_the_window(&mut h);
    let sent = h.sent(1);
    assert!(
        !opens_or_offers(&sent),
        "the claimed drop still resolved: {sent:?}"
    );
    assert_eq!(tabs(&h, 2), vec![tab, b_tab]);
}

#[test]
fn unclaimed_drop_of_the_only_tab_does_nothing() {
    let mut h = harness(2);
    h.from(
        1,
        ClientMsg::CloseTab {
            tab: tabs(&h, 1)[1].into(),
        },
        RouterHarness::at(0),
    );
    let tab = tabs(&h, 1)[0];
    let workspaces = h.r.model.workspaces().count();
    let _ = h.sent(1);

    drop_tab(&mut h, 1, tab);
    assert!(
        h.sent(2)
            .contains(&ServerMsg::TabDropOffered { tab: tab.into() }),
        "window 2 was not offered the tab"
    );
    let last_chance = RouterHarness::at(deadline(&h) - 1);
    h.tick(last_chance);
    assert!(h.r.tab_drop.deadline().is_some(), "the drop ended early");

    past_the_window(&mut h);
    assert!(
        h.r.tab_drop.deadline().is_none(),
        "the drop is still pending"
    );
    let sent = h.sent(1);
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ServerMsg::OpenWindow { .. } | ServerMsg::WindowClosed)),
        "{sent:?}"
    );
    assert!(h.r.connections.shows(w(1)).is_some(), "the window closed");
    assert_eq!(tabs(&h, 1), vec![tab], "still has its tab");
    assert_eq!(h.r.model.workspaces().count(), workspaces);
}

#[test]
fn second_claim_is_ignored() {
    let mut h = harness(3);
    let tab = tabs(&h, 1)[1];
    drop_tab(&mut h, 1, tab);
    for n in [2, 3] {
        assert!(
            h.sent(n)
                .contains(&ServerMsg::TabDropOffered { tab: tab.into() }),
            "window {n} was not offered the tab"
        );
    }

    claim(&mut h, 2, tab, None, RouterHarness::at(1));
    assert!(
        h.r.tab_drop.deadline().is_none(),
        "the router kept the offer after the first claim"
    );
    claim(&mut h, 3, tab, None, RouterHarness::at(2));
    assert!(
        !h.sent(3).iter().any(|m| matches!(
            m,
            ServerMsg::Workspace(view) if view.tabs.iter().any(|t| t.id == tab.into())
        )),
        "window 3 was sent the tab"
    );
    past_the_window(&mut h);

    assert_eq!(tabs(&h, 1).len(), 1);
    assert_eq!(tabs(&h, 2).len(), 2, "the first claimer has the tab");
    assert!(tabs(&h, 2).contains(&tab));
    assert_eq!(tabs(&h, 3).len(), 1, "the other's tab count is unchanged");
    let sent = h.sent(1);
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ServerMsg::OpenWindow { .. })),
        "{sent:?}"
    );
}

#[test]
fn source_leaving_cancels_the_drop() {
    let mut h = harness(2);
    let ws = h.r.connections.workspace_of(w(1)).expect("a window");
    let before = tabs(&h, 1);
    let tab = before[1];
    drop_tab(&mut h, 1, tab);
    assert!(
        h.sent(2)
            .contains(&ServerMsg::TabDropOffered { tab: tab.into() }),
        "window 2 was not offered the tab"
    );

    h.from(1, ClientMsg::Detach, RouterHarness::at(1));
    assert!(
        h.r.connections.shows(w(1)).is_none(),
        "window 1 did not leave"
    );
    assert!(
        h.r.tab_drop.deadline().is_none(),
        "window 1 leaving did not cancel its drop"
    );
    claim(&mut h, 2, tab, None, RouterHarness::at(2));
    past_the_window(&mut h);

    assert_eq!(tabs(&h, 2).len(), 1, "the claim took the tab");
    let sent = h.sent(2);
    assert!(
        !sent
            .iter()
            .any(|m| matches!(m, ServerMsg::OpenWindow { .. })),
        "{sent:?}"
    );
    assert_eq!(tabs_of(&h, ws), before, "the tab left its workspace");
}

/// [`harness`]`(2)` with window 2 in `mode`; with `detached`, window 3 attached and detached first, its workspace
/// returned.
fn switching(mode: WindowModeView, detached: bool) -> (RouterHarness, Option<WorkspaceId>) {
    let mut h = harness(2);
    let d = detached.then(|| {
        h.attach(3, AttachTo::Default);
        let d = h.r.connections.workspace_of(w(3)).expect("a window");
        h.from(3, ClientMsg::Detach, RouterHarness::at(0));
        d
    });
    h.from(
        2,
        ClientMsg::SetPrefs(ClientPrefs {
            window_mode: mode,
            auto_workspace_per_repo: false,
        }),
        RouterHarness::at(0),
    );
    for n in 1..=3 {
        let _ = h.sent(n);
    }
    (h, d)
}

/// Whether window `by` types into terminal `t`: the router writes it there.
fn types(h: &mut RouterHarness, by: u64, t: TerminalId, now: Moment) -> bool {
    let _ = h.terminal(t).take_written();
    h.from(
        by,
        ClientMsg::Text {
            term: t.get().into(),
            text: WireText::cut("typed"),
        },
        now,
    );
    h.terminal(t).take_written() == b"typed"
}

#[test]
fn a_claimed_drop_of_a_switching_window_s_only_tab_shows_a_detached_workspace_there() {
    for mode in [WindowModeView::Switcher, WindowModeView::Single] {
        let (mut h, d) = switching(mode, true);
        let d = d.expect("a detached workspace");
        let tab = tabs(&h, 2)[0];
        let moved = h.r.connections.terms_of(w(2))[0];

        drop_tab(&mut h, 2, tab);
        let last_chance = RouterHarness::at(deadline(&h) - 1);
        claim(&mut h, 1, tab, None, last_chance);

        let sent = h.sent(2);
        assert!(
            !sent.iter().any(|m| matches!(m, ServerMsg::WindowClosed)),
            "{mode:?}: window 2 closed: {sent:?}"
        );
        assert_eq!(h.r.connections.workspace_of(w(2)), Some(d), "{mode:?}");
        assert!(
            tabs(&h, 1).contains(&tab),
            "{mode:?}: window 1 lacks the tab"
        );
        assert!(
            !types(&mut h, 2, moved, last_chance),
            "{mode:?}: window 2 reached the moved terminal"
        );
        assert!(
            types(&mut h, 1, moved, last_chance),
            "{mode:?}: window 1 did not"
        );
        let shown = tabs_of(&h, d)[0];
        let term = h.r.model.workspace(d).expect("a workspace").tabs[0]
            .layout
            .terminals()[0];
        assert_eq!(tabs(&h, 2), vec![shown], "{mode:?}");
        assert!(
            types(&mut h, 2, term, last_chance),
            "{mode:?}: window 2 did not reach its new workspace"
        );
    }
}

#[test]
fn a_claimed_drop_of_a_switching_window_s_only_tab_closes_it_with_nothing_detached() {
    for mode in [WindowModeView::Switcher, WindowModeView::Single] {
        let (mut h, _) = switching(mode, false);
        let tab = tabs(&h, 2)[0];

        drop_tab(&mut h, 2, tab);
        let last_chance = RouterHarness::at(deadline(&h) - 1);
        claim(&mut h, 1, tab, None, last_chance);

        let sent = h.sent(2);
        assert!(
            sent.iter().any(|m| matches!(m, ServerMsg::WindowClosed)),
            "{mode:?}: window 2 stayed: {sent:?}"
        );
        assert!(
            tabs(&h, 1).contains(&tab),
            "{mode:?}: window 1 lacks the tab"
        );
    }
}

/// What runs in a scratch terminal and keeps its shell's pid in front, set up by the case's function.
type Runs = fn(&mut RouterHarness, TerminalId);

/// A claim of a window's only tab would end its scratch terminal: refused while that runs something closing it would
/// end, though its shell's pid is in front.
#[test]
fn a_claim_is_refused_while_the_scratch_runs_a_program_with_the_shells_pid() {
    let cases: [(&str, Runs, bool); 4] = [
        ("a shell at its prompt", |_, _| {}, false),
        (
            "an execed program",
            |h, t| {
                prints(h, t, START);
                h.terminal(t).set_replaced(true);
            },
            true,
        ),
        (
            "a launched command",
            |h, t| h.r.status.mark_command(t),
            true,
        ),
        (
            "an agent behind the shell",
            |h, terminal| {
                let running = true;
                let ev = AgentEvent::Background { terminal, running };
                h.msg(RouterMsg::Agent(ev), RouterHarness::at(0));
            },
            true,
        ),
    ];
    for (what, runs, refused) in cases {
        let mut h = harness(2);
        h.from(2, ClientMsg::ToggleScratch, RouterHarness::at(0));
        let ws = h.r.connections.workspace_of(w(2)).expect("window 2's");
        let scratch = h.r.model.workspace(ws).and_then(|wk| wk.scratch);
        // The last poll saw a shell at its prompt: the claim asks the terminal again.
        h.r.poll_status();
        runs(&mut h, scratch.expect("a scratch terminal").terminal);
        let tab = tabs(&h, 2)[0];
        drop_tab(&mut h, 2, tab);
        let _ = h.sent(2);
        claim(&mut h, 1, tab, None, RouterHarness::at(1));
        assert_eq!(tabs(&h, 1).contains(&tab), !refused, "{what}");
        let told = h
            .sent(2)
            .contains(&ServerMsg::notice(super::SCRATCH_BUSY_REFUSAL));
        assert_eq!(told, refused, "{what}");
    }
}

/// A claim of a window's only tab ends its scratch terminal: Recently closed has the folder that is in now, not the
/// one last looked at.
#[test]
fn a_claim_that_ends_the_scratch_notes_its_folder() {
    let mut h = harness(2);
    h.from(2, ClientMsg::ToggleScratch, RouterHarness::at(0));
    let ws = h.r.connections.workspace_of(w(2)).expect("window 2's");
    let scratch = h.r.model.workspace(ws).and_then(|wk| wk.scratch);
    let scratch = scratch.expect("a scratch terminal").terminal;
    h.terminal(scratch).set_cwd(Some("/moved".to_owned()));
    let tab = tabs(&h, 2)[0];
    drop_tab(&mut h, 2, tab);
    claim(&mut h, 1, tab, None, RouterHarness::at(1));
    let closed = h.r.model.recently_closed();
    let folders: Vec<_> = closed.iter().map(|s| s.cwd.as_deref()).collect();
    assert_eq!(folders, [Some("/moved")]);
}
