use std::time::Duration;

use witty_core::{ContextFolder, Launch, TerminalId as CoreId};
use witty_protocol::{AttachTo, ClientMsg, MouseKind};

use super::*;
use crate::Intervals;
use crate::router::test_support::{self, LIVENESS, RouterHarness};
use crate::router::workspaces::PendingWhat;
use crate::router::{Moment, RouterMsg, Wake};

/// Window 1 shows a terminal with mouse reporting on (SGR encoding);
/// window 2 shows another workspace.
struct Fixture {
    h: RouterHarness,
    term: CoreId,
    /// The turns' clock: every turn runs at this `Moment`, until a test moves it.
    now: Moment,
}

fn w(n: u64) -> WindowId {
    WindowId::from(n)
}

impl Fixture {
    fn new() -> Self {
        Self::with_modes(b"\x1b[?1000h\x1b[?1006h")
    }

    /// The fixture with `modes` fed to the terminal of window 1.
    fn with_modes(modes: &[u8]) -> Self {
        Self::with(modes, Intervals::default())
    }

    /// The fixture with `intervals` for the router's time limits.
    fn with_intervals(intervals: Intervals) -> Self {
        Self::with(b"\x1b[?1000h\x1b[?1006h", intervals)
    }

    fn with(modes: &[u8], intervals: Intervals) -> Self {
        let mut cfg = test_support::config();
        cfg.intervals = intervals;
        let mut h = RouterHarness::new(cfg);
        h.attach(1, AttachTo::Default);
        h.attach(
            2,
            AttachTo::NewWorkspace {
                cwd_from: None,
                name: None,
            },
        );
        let now = h.r.now;
        // The status and busy polls stay out of these turns.
        h.next_poll = now.at + LIVENESS;
        let term =
            h.r.connections
                .terms_of(w(1))
                .first()
                .copied()
                .expect("window 1's terminal");
        let f = Self { h, term, now };
        f.feed(modes);
        f
    }

    fn turn(&mut self, msg: RouterMsg) {
        self.turn_of(Wake::Msg(msg), self.now);
    }

    /// One loop turn of `wake` at `now`.
    fn turn_of(&mut self, wake: Wake, now: Moment) {
        match wake {
            Wake::Msg(m) => self.h.msg(m, now),
            Wake::Timeout => self.h.tick(now),
            Wake::Shutdown | Wake::Live(_) | Wake::LiveGone | Wake::ShutdownGone => {
                unreachable!("these tests turn on messages and timers only")
            }
        }
    }

    /// The fixture's clock `ahead` later.
    fn later(&self, ahead: Duration) -> Moment {
        Moment {
            at: self.now.at + ahead,
            unix: witty_core::UnixSeconds(self.now.unix.0 + ahead.as_secs()),
            unix_ms: witty_core::UnixMillis(
                self.now.unix_ms.0 + u64::try_from(ahead.as_millis()).expect("a short time"),
            ),
        }
    }

    fn from(&mut self, window: u64, msg: ClientMsg) {
        self.turn(RouterMsg::FromClient(w(window), msg));
    }

    /// Window 1 reports `kind` of the left button at (`col`, `row`).
    fn mouse(&mut self, kind: MouseKind, col: u16, row: u16) {
        self.mouse_from(1, kind, col, row);
    }

    /// `window` reports `kind` of the left button at (`col`, `row`) to the
    /// terminal.
    fn mouse_from(&mut self, window: u64, kind: MouseKind, col: u16, row: u16) {
        let mut event = MouseEvent::default();
        event.kind = kind;
        event.col = col;
        event.row = row;
        let term = TerminalId::from(self.term.get());
        self.from(window, ClientMsg::Mouse { term, event });
    }

    /// The terminal's program prints `modes`.
    fn feed(&self, modes: &[u8]) {
        self.h.terminal(self.term).output(modes);
    }

    /// Window 1 switches to a new workspace.
    fn switch_window_1(&mut self) {
        self.from(
            1,
            ClientMsg::SwitchWorkspace {
                to: AttachTo::NewWorkspace {
                    cwd_from: None,
                    name: None,
                },
                launch: None,
            },
        );
        assert!(
            !self.h.r.connections.terms_of(w(1)).contains(&self.term),
            "no switch"
        );
    }

    /// What the terminal was written since the last call, as text.
    fn take_written(&self) -> String {
        let bytes = self.h.terminal(self.term).take_written();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// Window 1 drops its tab outside and window 2 claims it.
    fn move_tab_to_window_2(&mut self) {
        let tab = self.tab();
        self.from(1, ClientMsg::DropTabOutside { tab });
        self.from(2, ClientMsg::ClaimDroppedTab { tab, index: None });
        assert!(
            self.h.r.connections.terms_of(w(2)).contains(&self.term),
            "the tab did not move to window 2"
        );
    }

    /// Window 1's tab with the terminal (its first).
    fn tab(&self) -> witty_protocol::TabId {
        let ws = self.h.r.connections.workspace_of(w(1)).expect("a window");
        self.h
            .r
            .model
            .workspace(ws)
            .and_then(|wk| wk.tabs.first())
            .map(|t| t.id.into())
            .expect("window 1's tab")
    }

    /// A press at (1, 1), then a move to (4, 2): the press reached the
    /// terminal.
    fn hold(&mut self) {
        self.mouse(MouseKind::Press, 1, 1);
        self.mouse(MouseKind::Move, 4, 2);
        assert_eq!(self.take_written(), "\x1b[<0;2;2M", "the press");
    }
}

/// The left button's release at (4, 2), SGR encoded.
const RELEASE: &str = "\x1b[<0;5;3m";

#[test]
fn a_held_press_is_released_when_its_tab_moves_to_another_window() {
    let mut f = Fixture::new();
    f.hold();

    f.move_tab_to_window_2();

    assert_eq!(f.take_written(), RELEASE);
    assert!(f.h.r.held_presses.is_empty(), "the press is still held");
}

/// The drop is unclaimed, so the tab opens in a new window when the
/// claim window ends: a loop turn with no message.
#[test]
fn a_held_press_is_released_when_its_tab_is_dragged_into_a_new_window() {
    let mut f = Fixture::new();
    f.from(1, ClientMsg::NewTab { cwd_from: None });
    f.hold();
    let tab = f.tab();
    f.from(1, ClientMsg::DropTabOutside { tab });
    assert_eq!(f.take_written(), "", "released before the tab moved");

    let due = f.later(f.h.r.intervals.drop_claim);
    f.turn_of(Wake::Timeout, due);

    assert!(
        !f.h.r.connections.terms_of(w(1)).contains(&f.term),
        "no move"
    );
    assert_eq!(f.take_written(), RELEASE);
    assert!(f.h.r.held_presses.is_empty(), "the press is still held");
}

#[test]
fn a_held_press_is_released_when_its_window_switches_workspace() {
    let mut f = Fixture::new();
    f.hold();

    f.switch_window_1();

    assert_eq!(f.take_written(), RELEASE);
    assert!(f.h.r.held_presses.is_empty(), "the press is still held");
}

#[test]
fn a_held_press_is_released_when_its_windows_connection_drops() {
    let mut f = Fixture::new();
    f.hold();

    f.turn(RouterMsg::ClientGone(w(1)));

    assert_eq!(f.take_written(), RELEASE);
    assert!(f.h.r.held_presses.is_empty(), "the press is still held");
}

/// A press lost while a handoff runs is not released then: written after the old server waited for its writers, the
/// release could still wait in one when it exits. After an abort it is released, once.
#[test]
fn a_lost_press_waits_out_a_handoff_and_is_released_after_an_abort() {
    let mut f = Fixture::new();
    f.hold();
    f.h.r.takeover.set_paused();

    f.turn(RouterMsg::ClientGone(w(1)));
    f.turn_of(Wake::Timeout, f.later(Duration::from_millis(1)));
    assert_eq!(f.take_written(), "", "released while the handoff ran");

    f.h.r.abort_takeover("the test says no");
    f.turn_of(Wake::Timeout, f.later(Duration::from_millis(2)));
    assert_eq!(f.take_written(), RELEASE, "not released after the abort");
    f.turn_of(Wake::Timeout, f.later(Duration::from_millis(3)));
    assert_eq!(f.take_written(), "", "released twice");
    assert!(f.h.r.held_presses.is_empty(), "the press is still held");
}

#[test]
fn a_released_press_is_not_released_again_when_its_tab_moves() {
    let mut f = Fixture::new();
    f.hold();
    f.mouse(MouseKind::Release, 4, 2);
    assert_eq!(f.take_written(), RELEASE, "the window's release");

    f.move_tab_to_window_2();

    assert_eq!(f.take_written(), "", "a second release");
}

/// Reporting turns on after the unreported press: a press held anyway would
/// be released (and written) when the tab moves.
#[test]
fn without_mouse_reporting_a_press_is_not_held() {
    let mut f = Fixture::with_modes(b"");
    f.mouse(MouseKind::Press, 1, 1);
    assert!(f.h.r.held_presses.is_empty(), "an unreported press is held");
    f.feed(b"\x1b[?1000h\x1b[?1006h");

    f.move_tab_to_window_2();

    assert_eq!(f.take_written(), "", "an unreported press was released");
}

/// The exit removes the terminal's handle before the release check, so no
/// write is possible: what this pins is that the check neither panics on
/// the missing terminal nor keeps its press.
#[test]
fn a_held_press_whose_terminal_exits_is_dropped_unwritten() {
    let mut f = Fixture::new();
    f.hold();

    f.turn(RouterMsg::TermExited(f.term, Some(0)));

    assert!(f.h.r.held_presses.is_empty(), "the press is still held");
}

/// A terminal stopped after a panic is being killed: its lost press is
/// dropped, not encoded by the engine that panicked.
#[test]
fn a_held_press_on_a_stopped_terminal_is_dropped_unwritten() {
    let mut f = Fixture::new();
    f.hold();
    f.h.r.terminals.stopped_mut().insert(f.term);

    f.move_tab_to_window_2();

    assert_eq!(f.take_written(), "", "a stopped terminal was written");
    assert!(f.h.r.held_presses.is_empty(), "the press is still held");
}

/// A stale release or move from a window that cannot reach the terminal
/// (here window 2, which shows another workspace) is refused: window 1's
/// press stays held at its cell and is released when window 1 loses the
/// terminal.
#[test]
fn mouse_input_from_a_window_without_reach_leaves_a_held_press_alone() {
    let mut f = Fixture::new();
    f.hold();

    f.mouse_from(2, MouseKind::Release, 6, 0);
    f.mouse_from(2, MouseKind::Move, 7, 0);

    assert_eq!(f.take_written(), "", "window 2 reached the terminal");
    assert!(!f.h.r.held_presses.is_empty(), "window 2 ended the press");
    f.switch_window_1();
    assert_eq!(f.take_written(), RELEASE);
}

/// A claim is judged at the claiming turn's `now`, not at a clock read of its
/// own: one millisecond before the deadline it takes the tab, at the deadline
/// it is refused, and the `Timeout` turn at the deadline opens the tab in a
/// new window.
#[test]
fn a_dropped_tab_is_claimable_until_its_deadline_at_the_turns_now() {
    let ms = Duration::from_millis;
    let claim = |f: &mut Fixture, tab, at: Duration| {
        let now = f.later(at);
        f.turn_of(
            Wake::Msg(RouterMsg::FromClient(
                w(2),
                ClientMsg::ClaimDroppedTab { tab, index: None },
            )),
            now,
        );
    };

    let mut f = Fixture::new();
    f.from(1, ClientMsg::NewTab { cwd_from: None });
    let tab = f.tab();
    f.from(1, ClientMsg::DropTabOutside { tab });
    claim(
        &mut f,
        tab,
        Intervals::default().drop_claim.saturating_sub(ms(1)),
    );
    assert!(
        f.h.r.connections.terms_of(w(2)).contains(&f.term),
        "a claim one millisecond before the deadline did not take the tab"
    );

    let mut f = Fixture::new();
    f.from(1, ClientMsg::NewTab { cwd_from: None });
    let tab = f.tab();
    f.from(1, ClientMsg::DropTabOutside { tab });
    claim(&mut f, tab, Intervals::default().drop_claim);
    assert!(
        !f.h.r.connections.terms_of(w(2)).contains(&f.term),
        "a claim at the deadline took the tab"
    );

    let mut f = Fixture::new();
    f.from(1, ClientMsg::NewTab { cwd_from: None });
    let tab = f.tab();
    f.from(1, ClientMsg::DropTabOutside { tab });
    let windows_before = f.h.r.model.workspaces().count();
    let due = f.later(f.h.r.intervals.drop_claim);
    f.turn_of(Wake::Timeout, due);
    assert!(
        f.h.r.tab_drop.deadline().is_none(),
        "the drop is still pending"
    );
    assert!(
        !f.h.r.connections.terms_of(w(1)).contains(&f.term),
        "no move"
    );
    assert_eq!(
        f.h.r.model.workspaces().count(),
        windows_before + 1,
        "the tab did not open a new workspace"
    );
}

/// A claim of a dropped tab at `after` the drop, in a router whose `drop_claim` is `drop_claim`: whether window 2
/// took the tab.
fn claimed_after(drop_claim: Duration, after: Duration) -> bool {
    let mut f = Fixture::with_intervals(Intervals {
        drop_claim,
        ..Intervals::default()
    });
    f.from(1, ClientMsg::NewTab { cwd_from: None });
    let tab = f.tab();
    f.from(1, ClientMsg::DropTabOutside { tab });
    let now = f.later(after);
    f.turn_of(
        Wake::Msg(RouterMsg::FromClient(
            w(2),
            ClientMsg::ClaimDroppedTab { tab, index: None },
        )),
        now,
    );
    f.h.r.connections.terms_of(w(2)).contains(&f.term)
}

/// With no time to claim in, the deadline is the drop's own `now`: a claim in that same turn is at the deadline,
/// and refused.
#[test]
fn a_drop_claim_of_zero_refuses_even_the_drops_own_turn() {
    assert!(!claimed_after(Duration::ZERO, Duration::ZERO));
}

/// With an hour to claim in, a claim just short of it takes the tab and one at the hour does not.
#[test]
fn a_drop_claim_of_an_hour_holds_the_tab_for_the_hour() {
    let hour = Duration::from_hours(1);
    assert!(claimed_after(
        hour,
        hour.saturating_sub(Duration::from_millis(1))
    ));
    assert!(!claimed_after(hour, hour));
}

/// Every timer a turn settles is judged at that turn's `now`: a tab drop, a
/// pending placement and a re-run come due together and one turn settles all
/// three. A turn whose `now` is before the previous turn's fires nothing early
/// and nothing twice.
#[test]
fn a_turn_uses_its_own_now_for_every_timer() {
    let ms = Duration::from_millis;
    let mut f = Fixture::new();
    f.h.next_poll = f.now.at + Duration::from_hours(24);
    f.from(1, ClientMsg::NewTab { cwd_from: None });
    let tab = f.tab();
    f.from(1, ClientMsg::DropTabOutside { tab });
    let ws = f.h.r.connections.workspace_of(w(1)).expect("a window");
    f.h.r.request_tab(
        w(1),
        ws,
        Some(ContextFolder::as_given("/somewhere".into())),
        PendingWhat::Launch(Launch::default()),
        None,
    );
    f.h.r.type_at_first_prompt(f.term, "ls".into());
    assert!(f.h.r.tab_drop.deadline().is_some(), "the drop");
    assert_eq!(f.h.r.placement.len(), 1, "the placement");
    assert!(f.h.r.terminals.reruns().contains_key(&f.term), "the re-run");
    let rerun_wait = f.h.r.intervals.rerun_prompt;
    assert!(
        rerun_wait > f.h.r.intervals.drop_claim && rerun_wait > f.h.r.intervals.placement_wait,
        "the re-run is the last to come due"
    );

    // Just short of every deadline: nothing is due.
    let early = f.later(f.h.r.intervals.placement_wait.saturating_sub(ms(1)));
    f.turn_of(Wake::Timeout, early);
    assert!(f.h.r.tab_drop.deadline().is_some(), "the drop fired early");
    assert_eq!(f.h.r.placement.len(), 1, "the placement fired early");
    assert!(
        f.h.r.terminals.reruns().contains_key(&f.term),
        "the re-run fired early"
    );

    // One turn, one `now`: all three are due.
    let due = f.later(rerun_wait);
    f.turn_of(Wake::Timeout, due);
    assert!(
        f.h.r.tab_drop.deadline().is_none(),
        "the drop is still pending"
    );
    assert!(f.h.r.placement.is_empty(), "the placement is still pending");
    assert!(
        f.h.r.terminals.reruns().is_empty(),
        "the re-run is still pending"
    );
    let (tabs, terms) = (f.h.r.model.workspaces().count(), f.h.r.terminals.len());

    // Adversarial: a turn before the previous turn's `now` fires nothing
    // early (a placement queued at the later `now` is not yet due) and
    // nothing twice (the settled three stay settled).
    f.h.r.request_tab(
        w(1),
        ws,
        Some(ContextFolder::as_given("/elsewhere".into())),
        PendingWhat::Launch(Launch::default()),
        None,
    );
    let before = f.later(ms(10));
    f.turn_of(Wake::Timeout, before);
    assert_eq!(f.h.r.placement.len(), 1, "a backward turn fired a timer");
    assert_eq!(
        (f.h.r.model.workspaces().count(), f.h.r.terminals.len()),
        (tabs, terms)
    );
    let due_again = f.later(rerun_wait + f.h.r.intervals.placement_wait);
    f.turn_of(Wake::Timeout, due_again);
    assert!(f.h.r.placement.is_empty(), "the placement never fired");
}
