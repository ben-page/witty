//! What a window does when its workspace ends, at a fake `now`: in switcher and single window mode it shows the
//! workspace detached most recently and stays open, closing only when none is detached; in window mode, or when its
//! connection is marked overflowed, it closes and takes no workspace.

use witty_core::{TerminalId, WindowId, WorkspaceId};
use witty_protocol::{AttachTo, ClientMsg, ClientPrefs, ServerMsg, WindowModeView, WireText};

use crate::router::Moment;
use crate::router::test_support::{RouterHarness, config};

fn w(n: u64) -> WindowId {
    WindowId::from(n)
}

fn at(ms: u64) -> Moment {
    RouterHarness::at(ms)
}

/// Windows 1 to 4, attached in order: window 1 shows `a` (one tab), windows 2 and 3 showed `d1` and `d2`, window 4
/// shows `k`.
struct State {
    h: RouterHarness,
    a: WorkspaceId,
    d1: WorkspaceId,
    d2: WorkspaceId,
    k: WorkspaceId,
}

/// The four windows; with `detach`, windows 2 then 3 detach, so `detached() == [d1, d2]`. Window 1 is sent `mode`
/// (`None` sends no prefs: the default). What the windows were sent so far is taken.
fn state(mode: Option<WindowModeView>, detach: bool) -> State {
    let mut h = RouterHarness::new(config());
    // The status and busy polls stay out of these turns.
    h.next_poll = at(3_600_000).at;
    // Every window attaches before any detaches: an `AttachTo::Default` after a detach takes the detached workspace.
    for n in 1..=4 {
        h.attach(n, AttachTo::Default);
    }
    let shown = |h: &RouterHarness, n| h.r.connections.workspace_of(w(n)).expect("a window");
    let (a, d1, d2, k) = (shown(&h, 1), shown(&h, 2), shown(&h, 3), shown(&h, 4));
    if detach {
        h.from(2, ClientMsg::Detach, at(0));
        h.from(3, ClientMsg::Detach, at(0));
        assert_eq!(h.r.model.detached(), [d1, d2]);
    }
    if let Some(window_mode) = mode {
        h.from(
            1,
            ClientMsg::SetPrefs(ClientPrefs {
                window_mode,
                auto_workspace_per_repo: false,
            }),
            at(0),
        );
    }
    for n in 1..=4 {
        let _ = h.sent(n);
    }
    State { h, a, d1, d2, k }
}

/// The first terminal of workspace `ws`'s first tab.
fn first_terminal(h: &RouterHarness, ws: WorkspaceId) -> TerminalId {
    h.r.model.workspace(ws).expect("a workspace").tabs[0]
        .layout
        .terminals()[0]
}

/// Terminal `t`'s program exits with status 0; the router's turn runs at `at(1)`.
fn exit(h: &mut RouterHarness, t: TerminalId) {
    h.terminal(t).exit(Some(0));
    h.tick(at(1));
}

/// Whether `sent` holds a `WindowClosed`.
fn closed(sent: &[ServerMsg]) -> bool {
    sent.iter().any(|m| matches!(m, ServerMsg::WindowClosed))
}

/// Whether window `n` types `text` into terminal `t`: the router writes it there.
fn types(h: &mut RouterHarness, n: u64, t: TerminalId, text: &str) -> bool {
    let _ = h.terminal(t).take_written();
    h.from(
        n,
        ClientMsg::Text {
            term: t.get().into(),
            text: WireText::cut(text),
        },
        at(2),
    );
    h.terminal(t).take_written() == text.as_bytes()
}

/// Asserts `a` ended and window 1, still open, shows `d2`, given what it was sent since the end; `case` names the
/// case in a failure.
fn assert_shows_d2(s: &State, sent: &[ServerMsg], case: &str) {
    assert!(!closed(sent), "{case}: window 1 closed: {sent:?}");
    assert!(
        sent.iter()
            .any(|m| matches!(m, ServerMsg::Workspace(v) if v.id == s.d2.into())),
        "{case}: no view of the detached workspace: {sent:?}"
    );
    assert_eq!(
        s.h.r.model.workspace(s.d2).and_then(|wk| wk.shown_in),
        Some(w(1)),
        "{case}"
    );
    assert_eq!(s.h.r.model.detached(), [s.d1], "{case}");
    assert_eq!(s.h.r.connections.workspace_of(w(1)), Some(s.d2), "{case}");
    assert!(
        s.h.r.model.workspace(s.a).is_none(),
        "{case}: the workspace did not end"
    );
}

#[test]
fn a_switching_window_whose_last_terminal_exits_shows_the_most_recently_detached_workspace() {
    for mode in [WindowModeView::Switcher, WindowModeView::Single] {
        let mut s = state(Some(mode), true);
        let t = first_terminal(&s.h, s.a);

        exit(&mut s.h, t);
        let sent = s.h.sent(1);
        assert_shows_d2(&s, &sent, &format!("{mode:?}"));
        let list = sent
            .iter()
            .rev()
            .find_map(|m| match m {
                ServerMsg::Workspaces(l) => Some(l.clone()),
                _ => None,
            })
            .expect("a workspace list");
        assert!(
            list.iter().all(|e| e.id != s.a.into()),
            "{mode:?}: {list:?}"
        );
        assert!(
            list.iter().any(|e| e.id == s.d2.into() && e.shown),
            "{mode:?}: {list:?}"
        );
        let t2 = first_terminal(&s.h, s.d2);
        assert!(types(&mut s.h, 1, t2, "after"), "{mode:?}: input lost");
    }
}

#[test]
fn a_switching_window_closes_when_its_workspace_ends_with_nothing_detached() {
    for mode in [WindowModeView::Switcher, WindowModeView::Single] {
        let mut s = state(Some(mode), false);
        let t = first_terminal(&s.h, s.a);

        exit(&mut s.h, t);
        let sent = s.h.sent(1);
        assert!(closed(&sent), "{mode:?}: window 1 stayed: {sent:?}");
        for (n, ws) in [(2, s.d1), (3, s.d2), (4, s.k)] {
            assert_eq!(
                s.h.r.model.workspace(ws).and_then(|wk| wk.shown_in),
                Some(w(n)),
                "{mode:?}: window {n}"
            );
            assert_eq!(s.h.r.connections.workspace_of(w(n)), Some(ws));
        }
    }
}

#[test]
fn a_window_mode_window_closes_when_its_workspace_ends_though_one_is_detached() {
    for mode in [Some(WindowModeView::Window), None] {
        let mut s = state(mode, true);
        let t = first_terminal(&s.h, s.a);

        exit(&mut s.h, t);
        let sent = s.h.sent(1);
        assert!(closed(&sent), "{mode:?}: window 1 stayed: {sent:?}");
        assert_eq!(s.h.r.model.detached(), [s.d1, s.d2], "{mode:?}");
    }
}

#[test]
fn every_way_a_workspace_ends_switches_the_window() {
    type End = fn(&mut State);
    let ways: [(&str, End); 4] = [
        ("CloseTab", |s| {
            let tab = s.h.r.model.workspace(s.a).expect("a workspace").tabs[0].id;
            s.h.from(1, ClientMsg::CloseTab { tab: tab.into() }, at(1));
        }),
        ("CloseTerminal", |s| {
            let t = first_terminal(&s.h, s.a);
            s.h.from(
                1,
                ClientMsg::CloseTerminal {
                    term: t.get().into(),
                },
                at(1),
            );
        }),
        ("EndWorkspace from its window", |s| {
            let workspace = s.a.into();
            s.h.from(1, ClientMsg::EndWorkspace { workspace }, at(1));
        }),
        ("EndWorkspace from another window", |s| {
            let workspace = s.a.into();
            s.h.from(4, ClientMsg::EndWorkspace { workspace }, at(1));
        }),
    ];
    for (name, end) in ways {
        let mut s = state(Some(WindowModeView::Switcher), true);

        end(&mut s);
        let sent = s.h.sent(1);
        assert_shows_d2(&s, &sent, name);
        assert_eq!(s.h.r.connections.workspace_of(w(4)), Some(s.k), "{name}");
        assert_eq!(
            s.h.r.model.workspace(s.k).and_then(|wk| wk.shown_in),
            Some(w(4)),
            "{name}"
        );
    }
}

/// A connection marked overflowed is let go at the turn's detach point; meanwhile it takes no workspace, which would
/// otherwise end up shown in a window that is gone.
#[test]
fn a_marked_window_whose_workspace_ends_takes_no_workspace() {
    let mut s = state(Some(WindowModeView::Single), true);
    let t = first_terminal(&s.h, s.a);
    s.h.r.connections.mark_overflowed(w(1));

    // A marked connection's own messages may not be handled, so the end is applied directly.
    let fx = s.h.r.model.close_terminal(t, s.h.r.now.unix);
    s.h.r.apply(fx);
    assert_eq!(s.h.r.model.detached(), [s.d1, s.d2]);

    // Window 1 is let go.
    s.h.tick(at(1));
    assert_eq!(s.h.r.model.detached(), [s.d1, s.d2]);
    assert!(
        s.h.r.model.workspace(s.a).is_none(),
        "the workspace did not end"
    );
    assert!(
        s.h.r.connections.any(w(1)).is_none(),
        "window 1 was not let go"
    );
}
