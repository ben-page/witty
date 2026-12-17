//! Raising windows on X11 (#448), end to end: Witty's real windows on Xvfb under Openbox and under xfwm4, driven by
//! XTEST input and the tray's way in (a socket connection attached as the tray), judged by the window manager's
//! `_NET_ACTIVE_WINDOW` and each window's `WM_HINTS` urgency. See the `x11` module for the desk.
//!
//! One test per window manager runs every case in order on one desk (one Xvfb, one window manager, one server),
//! and reports each case; the two tests take a process-wide lock, so they never run at once. The cases, run in the
//! order 1, 3, 4, 8, 2, 5, 6, 9, 10, 7 (case 3 searches the Overview for A's workspace name, which the moved tab's
//! terminal would match too):
//!
//! 1. New Window (its default key binding) after a click in window A: the new window is active.
//! 2. Move Tab to New Window (unbound by default; the sandbox's `config.toml` binds it) after New Tab in A: the new
//!    window is active.
//! 3. In window B, the Overview by its key binding, A's terminal found by typing its workspace's name in the search
//!    box, Enter: A is active.
//! 4. `RaiseWorkspace` from the tray's connection with a token made from the X server's time after a click in B
//!    (the tray's `click_token`): A is active.
//! 8. `Reveal` of A's terminal from the tray's connection with a token made from the X server's time after a click
//!    in B: A is active.
//! 5. A token taken, then typing in another program's window (which sets its `_NET_WM_USER_TIME`), then
//!    `RaiseWorkspace` with the older token: the target is not active, and its urgency hint is set within 2 s. Only
//!    where the window manager refuses older activations: xfwm4 with `prevent_focus_stealing` (the desk turns it
//!    on); Openbox grants every activation, so there the case reports itself not applicable.
//! 6. `RaiseWorkspace` with no token: not active, urgency hint set.
//! 9. A click in A, its `_NET_WM_USER_TIME` left to settle, then typing in A: within 2 s A's `_NET_WM_USER_TIME` (on
//!    the window its `_NET_WM_USER_TIME_WINDOW` names, if any) is set and not older than the X server's time read
//!    just before the typing.
//! 10. A click in A, its user time left to settle, the X server's time read, then (20 ms later) typing in A, then
//!     another program asks to activate its own window with the time read before the typing: the window manager
//!     refuses it (the other window demands attention within 2 s) and A keeps focus. Only where the window manager
//!     refuses older activations (xfwm4, as case 5).
//! 7. Across the run, no Witty window sent `_NET_ACTIVE_WINDOW` with time 0 (`CurrentTime`), every one it sent
//!    says source 1 (an application), and at least one was sent. A request counts as a Witty window's by the
//!    window's `WM_CLASS` when the request arrived, or, for a window gone by then, by whether it was ever seen as a
//!    Witty window; so a window closed since still counts. The root listener is synced first, so no request
//!    delivered before the case is missed.
//!
//! A tab dropped outside its window is not driven here (a pointer drag across windows); the hand check covers it.
//! The tests are `#[ignore]`d: they need Xvfb, openbox, xfwm4, dbus-run-session and lavapipe, which the gate cannot
//! be expected to have; run with `--ignored`, a missing one fails the test, naming it. `scripts/check-ignored.sh x11`
//! runs them (and first builds `witty-server` and `witty-keeper`, which the desk needs beside `witty`).
//!
//! Run them with `cargo test -p witty-client-app --test x11_raise -- --ignored --nocapture`; each test prints every
//! case's result and its window manager's counts. A filter picks a window manager (`raising_under_openbox`,
//! `raising_under_xfwm4`), never a case: the cases share one desk.
#![allow(clippy::expect_used)]

mod sandbox;
mod x11;

use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail, ensure};
use witty_config::{Action, Chord, default_bindings, parse_chord};
use witty_protocol::{OverviewView, WorkspaceId};
use x11::{ACTIVATE, URGENT, Win, Wm, X11Desk};
use x11rb::protocol::xproto::Window;

/// The two window managers' tests never run at once: each drives a desk of its own with lavapipe rendering, and
/// libtest runs a file's tests in parallel.
static ONE_DESK: Mutex<()> = Mutex::new(());

/// The chord Move Tab to New Window gets in the sandbox's config (it ships unbound); no default binding may hold
/// it, or the config is refused ([`setup`] checks).
const MOVE_TAB_CHORD: &str = "ctrl+shift+k";
/// How long case 3 waits for A after one round of the keys that pick its row.
const ROUND: Duration = Duration::from_secs(1);
/// Window A's workspace name, typed into the Overview's search box.
const ALPHA: &str = "alpha";
/// How long a window's user time must stay the same to count as settled: past the click's own update (winit writes
/// it as it reads the press) and a frame.
const SETTLE: Duration = Duration::from_millis(400);
/// How long case 10 gives Witty to record the typing before the other program's request; the case's verdict is the
/// window manager's.
const RECORD: Duration = Duration::from_secs(1);
/// How long case 10 waits between reading the X server's time and typing: X time counts milliseconds, so the typing
/// is then strictly later than the request's time.
const TICK: Duration = Duration::from_millis(20);

#[test]
#[ignore = "needs Xvfb, openbox, xfwm4, dbus-run-session and lavapipe"]
fn raising_under_openbox() {
    run(Wm::Openbox);
}

#[test]
#[ignore = "needs Xvfb, openbox, xfwm4, dbus-run-session and lavapipe"]
fn raising_under_xfwm4() {
    run(Wm::Xfwm4);
}

/// Starts the desk, runs every case, prints each case's result, and fails if any failed (or the desk does not
/// start, naming what it lacks).
fn run(wm: Wm) {
    let _one = ONE_DESK.lock().unwrap_or_else(PoisonError::into_inner);
    let mut desk = match X11Desk::start(wm) {
        Ok(desk) => desk,
        Err(e) => panic!("{wm:?}: the desk did not start: {e:#}"),
    };
    let results = cases(&mut desk, wm);
    let mut report = String::new();
    let (mut passed, mut failed, mut not_applicable) = (0, 0, 0);
    for (name, result) in &results {
        match result {
            Ok(None) => {
                passed += 1;
                let _ = writeln!(report, "{wm:?} {name}: ok");
            }
            Ok(Some(why)) => {
                not_applicable += 1;
                let _ = writeln!(report, "{wm:?} {name}: not applicable: {why}");
            }
            Err(e) => {
                failed += 1;
                let _ = writeln!(report, "{wm:?} {name}: FAILED: {e:#}");
            }
        }
    }
    let _ = writeln!(
        report,
        "{wm:?}: Passed: {passed}, Failed: {failed}, Not applicable: {not_applicable}"
    );
    // Written straight to stderr, so the counts show in a passing run too.
    let _ = std::io::stderr().write_all(report.as_bytes());
    assert!(failed == 0, "{report}\n{}", desk.logs(60));
}

/// The windows the cases share.
#[derive(Default)]
struct Windows {
    /// Window A, on workspace [`ALPHA`].
    a: Option<Win>,
    /// The window case 1 opened (window B), and its workspace.
    b: Option<(Win, WorkspaceId)>,
    /// The window case 2 opened, and its workspace.
    moved: Option<(Win, WorkspaceId)>,
}

/// A case's outcome: `Ok(None)` passed, `Ok(Some(why))` does not apply under this window manager, `Err` failed.
type CaseResult = (&'static str, Result<Option<&'static str>>);

fn cases(desk: &mut X11Desk, wm: Wm) -> Vec<CaseResult> {
    let mut w = Windows::default();
    let mut out: Vec<CaseResult> = Vec::new();
    if let Err(e) = setup(desk, &mut w) {
        out.push(("setup", Err(e)));
        return out;
    }
    let ran = |r: Result<()>| r.map(|()| None);
    out.push((
        "new_window_opens_active",
        ran(new_window_opens_active(desk, &mut w)),
    ));
    out.push((
        "raise_workspace_from_another_window",
        ran(raise_workspace_from_another_window(desk, &w)),
    ));
    out.push(("a_click_token_raises", ran(a_click_token_raises(desk, &w))));
    out.push((
        "a_click_token_reveals",
        ran(a_click_token_reveals(desk, &w)),
    ));
    out.push((
        "move_tab_to_new_window_opens_active",
        ran(move_tab_to_new_window_opens_active(desk, &mut w)),
    ));
    out.push((
        "an_older_token_is_refused",
        if wm.refuses_older_activations() {
            ran(an_older_token_is_refused(desk, &w))
        } else {
            Ok(Some(
                "Openbox grants every _NET_ACTIVE_WINDOW whatever its time (3.6.1, event.c: every activation counts \
                 as the user's), so it never refuses an older token",
            ))
        },
    ));
    out.push((
        "no_token_asks_for_attention",
        ran(no_token_asks_for_attention(desk, &w)),
    ));
    out.push((
        "typing_sets_the_user_time",
        ran(typing_sets_the_user_time(desk, &w)),
    ));
    out.push((
        "an_activation_older_than_the_typing_is_refused",
        if wm.refuses_older_activations() {
            ran(an_activation_older_than_the_typing_is_refused(desk, &w))
        } else {
            Ok(Some(
                "Openbox grants every _NET_ACTIVE_WINDOW whatever its time (3.6.1, event.c), so it never refuses \
                 an older one",
            ))
        },
    ));
    out.push((
        "no_current_time_request",
        ran(no_current_time_request(desk)),
    ));
    out
}

/// The default chord of `action`, from witty-config's defaults.
fn default_chord(action: Action) -> Result<Chord> {
    default_bindings()
        .into_iter()
        .find_map(|(chord, a)| (a == action).then_some(chord))
        .with_context(|| format!("{action:?} has no default binding"))
}

/// Binds Move Tab to New Window, then opens window A on a new workspace named [`ALPHA`], and waits for it to be
/// active and attached.
fn setup(desk: &mut X11Desk, w: &mut Windows) -> Result<()> {
    let chord = parse_chord(MOVE_TAB_CHORD)?;
    if let Some((_, taken_by)) = default_bindings().into_iter().find(|(c, _)| *c == chord) {
        bail!(
            "{MOVE_TAB_CHORD} is {taken_by:?}'s default chord: the sandbox's config would be refused"
        );
    }
    desk.write_config(&format!(
        "[keys]\n{} = \"{MOVE_TAB_CHORD}\"\n",
        Action::MoveTabToNewWindow.name()
    ))?;
    let a = desk.open("window-a", &["--new-workspace", "--name", ALPHA])?;
    desk.wait_active("window A to be active once mapped", a.xid, ACTIVATE)?;
    desk.wait_overview("window A's workspace to be shown", |ov| {
        workspace_named(ov, ALPHA)
            .filter(|ws| ws.window.is_some())
            .map(|_| ())
    })?;
    w.a = Some(a);
    Ok(())
}

fn workspace_named<'a>(
    ov: &'a OverviewView,
    name: &str,
) -> Option<&'a witty_protocol::OverviewWorkspace> {
    ov.workspaces.iter().find(|ws| ws.name.as_str() == name)
}

/// The id of the workspace shown in no window of `known` (by workspace id): the one a new window shows.
fn new_shown_workspace(desk: &mut X11Desk, known: &[WorkspaceId]) -> Result<WorkspaceId> {
    desk.wait_overview("the new window's workspace to be shown", |ov| {
        ov.workspaces
            .iter()
            .find(|ws| ws.window.is_some() && !known.contains(&ws.id))
            .map(|ws| ws.id)
    })
}

fn shown_workspaces(desk: &mut X11Desk) -> Result<Vec<WorkspaceId>> {
    desk.wait_overview("an Overview", |ov| {
        Some(
            ov.workspaces
                .iter()
                .filter(|ws| ws.window.is_some())
                .map(|ws| ws.id)
                .collect(),
        )
    })
}

fn need<T: Copy>(win: Option<T>, what: &str) -> Result<T> {
    win.with_context(|| format!("not run: {what} did not open"))
}

/// Case 1: a click in A, then New Window's default chord: the new window is active within 5 s.
fn new_window_opens_active(desk: &mut X11Desk, w: &mut Windows) -> Result<()> {
    let a = need(w.a, "window A")?;
    let before = desk.witty_windows()?;
    let shown = shown_workspaces(desk)?;
    desk.click(a.xid)?;
    desk.press(&default_chord(Action::NewWindow)?)?;
    let b = desk.wait_new_window("New Window's window", &before)?;
    w.b = Some((b, new_shown_workspace(desk, &shown)?));
    desk.wait_active("New Window's window to be active", b.xid, ACTIVATE)
}

/// Case 2: New Tab in A (two tabs), then Move Tab to New Window: the new window is active within 5 s.
fn move_tab_to_new_window_opens_active(desk: &mut X11Desk, w: &mut Windows) -> Result<()> {
    let a = need(w.a, "window A")?;
    desk.click(a.xid)?;
    desk.press(&default_chord(Action::NewTab)?)?;
    desk.wait_overview("window A's second tab", |ov| {
        workspace_named(ov, ALPHA)
            .filter(|ws| ws.tabs.len() == 2)
            .map(|_| ())
    })?;
    let before = desk.witty_windows()?;
    let shown = shown_workspaces(desk)?;
    desk.press(&parse_chord(MOVE_TAB_CHORD)?)?;
    let moved = desk.wait_new_window("Move Tab to New Window's window", &before)?;
    w.moved = Some((moved, new_shown_workspace(desk, &shown)?));
    desk.wait_active(
        "Move Tab to New Window's window to be active",
        moved.xid,
        ACTIVATE,
    )
}

/// Case 3: a click in B, the Overview by its default chord, Ctrl+F and A's workspace name in the search box (which
/// leaves A's one terminal), Down to the list, End to its last row (that terminal; the first is its group's
/// header), Enter: A is active. The row's keys repeat (a round a second, within the 5 s) until A is active: the
/// rows arrive from the server after the Overview opens, which nothing outside the window shows.
fn raise_workspace_from_another_window(desk: &mut X11Desk, w: &Windows) -> Result<()> {
    let a = need(w.a, "window A")?;
    let (b, _) = need(w.b, "window B")?;
    desk.click(b.xid)?;
    desk.press(&default_chord(Action::OpenOverview)?)?;
    desk.press(&parse_chord("ctrl+f")?)?;
    desk.type_text(ALPHA)?;
    // The Overview's rows come from the server after it opens, and nothing outside the window shows when they
    // have: until A is active, the keys that pick the row go again, each round given a second.
    let deadline = Instant::now() + ACTIVATE;
    let mut rounds = 0;
    loop {
        rounds += 1;
        desk.press(&parse_chord("down")?)?;
        desk.press(&parse_chord("end")?)?;
        desk.press(&parse_chord("enter")?)?;
        let left = deadline.saturating_duration_since(Instant::now());
        let round = desk.wait_active(
            "window A to be active after the Overview's Enter in B",
            a.xid,
            left.min(ROUND),
        );
        match round {
            Ok(()) => break,
            Err(e) if Instant::now() >= deadline => {
                return Err(e.context(format!("{rounds} rounds of Down, End, Enter")));
            }
            Err(_) => {}
        }
    }
    // Leave B as it was: its Overview closed.
    desk.click(b.xid)?;
    desk.press(&parse_chord("escape")?)?;
    desk.press(&parse_chord("escape")?)?;
    Ok(())
}

/// Case 4: a click in B, a token from the X server's time (the tray's), `RaiseWorkspace` for A's workspace: A is
/// active within 5 s.
fn a_click_token_raises(desk: &mut X11Desk, w: &Windows) -> Result<()> {
    let a = need(w.a, "window A")?;
    let (b, _) = need(w.b, "window B")?;
    let alpha = alpha_id(desk)?;
    desk.click(b.xid)?;
    let token = desk.click_token()?;
    desk.raise_workspace(alpha, Some(&token))?;
    desk.wait_active(
        "window A to be active after RaiseWorkspace with a click token",
        a.xid,
        ACTIVATE,
    )
}

/// Case 8: a click in B, a token from the X server's time, `Reveal` of A's terminal: A is active within 5 s.
fn a_click_token_reveals(desk: &mut X11Desk, w: &Windows) -> Result<()> {
    let a = need(w.a, "window A")?;
    let (b, _) = need(w.b, "window B")?;
    let term = desk.wait_overview("window A's terminal", |ov| {
        workspace_named(ov, ALPHA)
            .and_then(|ws| ws.tabs.first())
            .and_then(|tab| tab.terminals.first())
            .map(|t| t.view.id)
    })?;
    // `click` waits for B to be active; checked again here, since A (active after case 4) staying active
    // would otherwise pass this case with Reveal doing nothing.
    desk.click(b.xid)?;
    let before = desk.active()?;
    ensure!(
        before == Some(b.xid),
        "window B is not active after the click (the active window is {before:?})"
    );
    let token = desk.click_token()?;
    desk.reveal(term, Some(&token))?;
    desk.wait_active(
        "window A to be active after Reveal with a click token",
        a.xid,
        ACTIVATE,
    )
}

/// Case 5: a token, then typing in another program's window, then `RaiseWorkspace` for B's workspace with the older
/// token: B is not active, and its urgency hint is set within 2 s.
fn an_older_token_is_refused(desk: &mut X11Desk, w: &Windows) -> Result<()> {
    let (b, target) = need(w.b, "window B")?;
    ensure!(!desk.urgent(b.xid)?, "window B is urgent before the raise");
    let token = desk.click_token()?;
    let typed = desk.type_into_plain()?;
    let plain = desk.plain_window()?;
    desk.raise_workspace(target, Some(&token))?;
    desk.wait_urgent(
        "window B's urgency hint after a refused raise",
        b.xid,
        URGENT,
    )
    .with_context(|| {
        format!(
            "token {}, typed at {typed}, the active window {:?}, requests {:?}",
            token.as_str(),
            desk.active().ok().flatten(),
            desk.active_requests()
        )
    })?;
    let active = desk.active()?;
    ensure!(
        active == Some(plain),
        "the active window is {active:?}, not the typed-in window {plain:#x} (token {}, typed at {typed})",
        token.as_str()
    );
    Ok(())
}

/// Case 6: a click in another program's window, then `RaiseWorkspace` for the moved tab's workspace with no token:
/// not active, urgency hint set within 2 s.
fn no_token_asks_for_attention(desk: &mut X11Desk, w: &Windows) -> Result<()> {
    let (moved, target) = need(w.moved, "Move Tab to New Window's window")?;
    // Another program's window has the focus, whatever case 5 did.
    let plain = desk.plain_window()?;
    desk.click(plain)?;
    let before = desk.active()?;
    ensure!(
        !desk.urgent(moved.xid)?,
        "the target is urgent before the raise"
    );
    desk.raise_workspace(target, None)?;
    desk.wait_urgent(
        "the urgency hint after a raise with no token",
        moved.xid,
        URGENT,
    )?;
    let active = desk.active()?;
    ensure!(
        active == before,
        "the active window changed from {before:?} to {active:?}"
    );
    Ok(())
}

/// Case 7: every `_NET_ACTIVE_WINDOW` a Witty window sent this run carries a time and source 1, and some were sent.
fn no_current_time_request(desk: &mut X11Desk) -> Result<()> {
    let requests = desk.all_active_requests()?.wittys();
    ensure!(
        !requests.is_empty(),
        "no Witty window sent _NET_ACTIVE_WINDOW this run"
    );
    let bad: Vec<String> = requests
        .iter()
        .filter(|r| r.time == 0 || r.source != 1)
        .map(|r| format!("window {:#x} time {} source {}", r.window, r.time, r.source))
        .collect();
    if !bad.is_empty() {
        bail!(
            "{} of {} _NET_ACTIVE_WINDOW requests from Witty windows carry time 0 or a source other than 1: {bad:?}",
            bad.len(),
            requests.len()
        );
    }
    Ok(())
}

/// Whether X time `t` is not older than `since` (X times wrap: the later of two is the one less than half the
/// range ahead).
fn not_before(t: u32, since: u32) -> bool {
    t.wrapping_sub(since) < 1 << 31
}

/// Clicks `win`, lets its user time settle (the click's own update lands), and returns the X server's time then.
fn click_and_settle(desk: &X11Desk, win: Window) -> Result<(Option<u32>, u32)> {
    desk.click(win)?;
    let settled = desk.settled_user_time(win, SETTLE)?;
    Ok((settled, desk.server_time()?))
}

/// Types a key into the active window and erases it.
fn type_and_erase(desk: &X11Desk) -> Result<()> {
    desk.type_text("x")?;
    desk.press(&parse_chord("backspace")?)
}

/// Case 9: a click in A, its user time settled, typing in A: A's user time is set and not older than the server's
/// time read before the typing, within 2 s.
fn typing_sets_the_user_time(desk: &mut X11Desk, w: &Windows) -> Result<()> {
    let a = need(w.a, "window A")?;
    let (settled, before) = click_and_settle(desk, a.xid)?;
    type_and_erase(desk)?;
    desk.wait_for("window A's user time to reach the typing", URGENT, |d| {
        Ok(d.user_time(a.xid)?
            .filter(|&t| t != 0 && not_before(t, before))
            .map(|_| ()))
    })
    .with_context(|| {
        format!(
            "server time before the typing {before}, A's user time then {settled:?}, now {:?}",
            desk.user_time(a.xid).ok().flatten()
        )
    })
}

/// Case 10: a click in A, its user time settled, the server's time read, typing in A, then the desk's own window
/// asks to be activated with the time read before the typing: it demands attention within 2 s, and A stays active.
fn an_activation_older_than_the_typing_is_refused(desk: &mut X11Desk, w: &Windows) -> Result<()> {
    let a = need(w.a, "window A")?;
    let plain = desk.plain_window()?;
    let (_, before) = click_and_settle(desk, a.xid)?;
    ensure!(
        !desk.demands_attention(plain)?,
        "the other program's window demands attention before its request"
    );
    thread::sleep(TICK);
    type_and_erase(desk)?;
    // Not an error when it times out: the window manager judges the request either way.
    let recorded = desk
        .wait_for("window A's user time to pass the request's", RECORD, |d| {
            Ok(d.user_time(a.xid)?
                .filter(|&t| t != before && not_before(t, before)))
        })
        .ok();
    desk.request_activation(plain, before)?;
    let context = || {
        format!(
            "request time {before}, A's user time after the typing {recorded:?}, the active window {:?}",
            desk.active().ok().flatten()
        )
    };
    desk.wait_for(
        "the other program's window to demand attention after its older request",
        URGENT,
        |d| Ok(d.demands_attention(plain)?.then_some(())),
    )
    .with_context(context)?;
    let active = desk.active()?;
    ensure!(
        active == Some(a.xid),
        "the active window is {active:?}, not window A {:#x} ({})",
        a.xid,
        context()
    );
    Ok(())
}

fn alpha_id(desk: &mut X11Desk) -> Result<WorkspaceId> {
    desk.wait_overview("window A's workspace", |ov| {
        workspace_named(ov, ALPHA).map(|ws| ws.id)
    })
}
