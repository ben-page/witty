//! Raising windows on Wayland (#476), end to end: Witty's real windows under headless mutter, driven by key presses
//! through mutter's `RemoteDesktop` API, judged by mutter's focus log and by where typing goes. See the `mutter` module
//! for the desk.
//!
//! One test runs every case in order on one desk (one mutter, one server) and reports each case:
//!
//! 1. New Window (its default key binding) in window A: mutter moves the focus to the new window (window B), and
//!    typing goes into B's terminal.
//! 2. New Tab in B, then Move Tab to New Window (unbound by default; the sandbox's `config.toml` binds it): mutter
//!    moves the focus to the new window, and typing goes into the moved tab's terminal.
//!
//! In each case the token is checked on both sides of the launch: the opener got one from mutter (its window log's
//! `opening a window … token=true`, written before the launch) and the new window's process was started with one
//! (`XDG_ACTIVATION_TOKEN` in its `/proc/<pid>/environ`).
//!
//! What it does not prove: that the new window hands the token to mutter, or that the token is what gives it the
//! focus. mutter's default `focus-new-windows` (`smart`) focuses a new window started with no token too (a `witty`
//! started by hand while A had the focus took it). Under `strict`, headless mutter 51 focused no new window, with a
//! token or without: neither Witty's nor a GTK 4 window opened with a token from a focused GTK 4 window (mutter
//! logged `not taking focus` and startup id `(none)` for each), so `strict` cannot tell them apart either.
//! It does not check that the new window is "not asking for attention" either: nothing here reads the toolkit's
//! attention request.
//! A tab dropped outside its window is not driven here (a pointer drag across windows): the hand check covers it.
//!
//! The test is `#[ignore]`d: it needs mutter (with its `RemoteDesktop` API), dbus-run-session and lavapipe, which the
//! gate cannot be expected to have; run with `--ignored`, a missing one fails the test, naming it.
//! `scripts/check-ignored.sh wayland` runs it (and first builds `witty-server` and `witty-keeper`, which the desk
//! needs beside `witty`). Run it with `cargo test -p witty-client-app --test wayland_raise -- --ignored --nocapture`;
//! it prints every case's result and the counts.

mod mutter;
mod sandbox;

use std::fmt::Write as _;
use std::io::Write as _;
use std::time::Instant;

use anyhow::{Context as _, Result, bail, ensure};
use mutter::{APPEAR, MutterDesk, TYPED};
use witty_config::{Action, Chord, default_bindings, parse_chord};

/// The chord Move Tab to New Window gets in the sandbox's config (it ships unbound); no default binding may hold
/// it, or the config is refused ([`setup`] checks).
const MOVE_TAB_CHORD: &str = "ctrl+shift+k";
/// Window A's workspace name.
const ALPHA: &str = "alpha";
/// Window A's log, which every window it opens (and every window those open) shares.
const LOG: &str = "window-a";

#[test]
#[ignore = "needs mutter, dbus-run-session and lavapipe"]
fn raising_under_mutter() {
    let mut desk = match MutterDesk::start() {
        Ok(desk) => desk,
        Err(e) => panic!("the desk did not start: {e:#}"),
    };
    let results = cases(&mut desk);
    let mut report = String::new();
    let (mut passed, mut failed) = (0, 0);
    for (name, result) in &results {
        match result {
            Ok(seen) => {
                passed += 1;
                let _ = writeln!(report, "mutter {name}: ok: {seen}");
            }
            Err(e) => {
                failed += 1;
                let _ = writeln!(report, "mutter {name}: FAILED: {e:#}");
            }
        }
    }
    let _ = writeln!(report, "mutter: Passed: {passed}, Failed: {failed}");
    // Written straight to stderr, so the counts show in a passing run too.
    let _ = std::io::stderr().write_all(report.as_bytes());
    assert!(failed == 0, "{report}\n{}", desk.logs(60));
}

/// A window, by mutter's id for it and its terminal's id.
#[derive(Clone)]
struct Win {
    /// mutter's id (`W3`).
    id: String,
    /// The terminal typing reaches in it.
    terminal: u64,
    /// How many rounds of typing that took ([`MutterDesk::typed_terminal`]): 1 unless keys were lost.
    rounds: u32,
    /// Its process's `XDG_ACTIVATION_TOKEN` (A, started by the test, has none).
    token: Option<String>,
}

/// The windows the cases share.
#[derive(Default)]
struct Windows {
    a: Option<Win>,
    /// The window case 1 opened.
    b: Option<Win>,
}

/// A case's outcome: `Ok` with what it saw, or `Err`.
type CaseResult = (&'static str, Result<String>);

fn cases(desk: &mut MutterDesk) -> Vec<CaseResult> {
    let mut w = Windows::default();
    let mut out: Vec<CaseResult> = Vec::new();
    if let Err(e) = setup(desk, &mut w) {
        out.push(("setup", Err(e)));
        return out;
    }
    out.push((
        "new_window_opens_focused",
        new_window_opens_focused(desk, &mut w),
    ));
    out.push((
        "move_tab_to_new_window_opens_focused",
        move_tab_to_new_window_opens_focused(desk, &w),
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

/// Binds Move Tab to New Window, then opens window A on a new workspace named [`ALPHA`], waits for it to have the
/// focus, and finds its terminal by typing.
fn setup(desk: &mut MutterDesk, w: &mut Windows) -> Result<()> {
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
    desk.open(LOG, &["--new-workspace", "--name", ALPHA])?;
    let id = desk.wait_focus_away("window A to have the focus once mapped", None, APPEAR)?;
    let (terminal, rounds) = desk
        .typed_terminal(APPEAR)
        .context("typing into window A")?;
    w.a = Some(Win {
        id,
        terminal,
        rounds,
        token: None,
    });
    Ok(())
}

fn need(win: Option<&Win>, what: &str) -> Result<Win> {
    win.cloned()
        .with_context(|| format!("not run: {what} did not open"))
}

/// Presses `chord` in the focused window `from`, then checks the window it opens: the opener had a token for it
/// (the window log's `token=true`), it takes the focus from `from`, typing reaches a terminal in it, and its process
/// was started with that token (`XDG_ACTIVATION_TOKEN` in its environment). Returns it.
fn opens_focused(desk: &mut MutterDesk, what: &str, from: &Win, chord: &Chord) -> Result<Win> {
    let known = desk.openings(LOG).len();
    let processes: Vec<u32> = desk
        .witty_processes()
        .into_iter()
        .map(|(pid, _)| pid)
        .collect();
    desk.press(chord)?;
    let opening = desk.wait_opening(&format!("{what} to be opened"), LOG, known)?;
    ensure!(
        opening.contains("token=true"),
        "{what} was opened with no activation token: {opening}"
    );
    let id = desk
        .wait_focus_away(&format!("{what} to have the focus"), Some(&from.id), APPEAR)
        .with_context(|| match desk.typed_terminal(TYPED) {
            Ok((t, _)) => format!(
                "typing went to terminal {t} (the old window's is {})",
                from.terminal
            ),
            Err(e) => format!("typing reached no terminal: {e:#}"),
        })?;
    let (terminal, rounds) = desk
        .typed_terminal(TYPED)
        .context("typing into the new window")?;
    let now = desk.focused();
    ensure!(
        now.as_deref() == Some(id.as_str()),
        "the focus moved on from {what} ({id}) to {now:?}"
    );
    // Read once the window has the focus, so the new process has long since run `witty` (not a fork of its opener
    // with the opener's environment).
    let new: Vec<(u32, Option<String>)> = desk
        .witty_processes()
        .into_iter()
        .filter(|(pid, _)| !processes.contains(pid))
        .collect();
    let [(pid, token)] = new.as_slice() else {
        bail!("{what}: not one new witty process but {new:?}");
    };
    ensure!(
        token.is_some(),
        "{what}'s process {pid} was started with no XDG_ACTIVATION_TOKEN"
    );
    Ok(Win {
        id,
        terminal,
        rounds,
        token: token.clone(),
    })
}

/// Case 1: New Window's default chord in A: the new window opens with a token, has the focus, and typing reaches its
/// terminal, not A's.
fn new_window_opens_focused(desk: &mut MutterDesk, w: &mut Windows) -> Result<String> {
    let a = need(w.a.as_ref(), "window A")?;
    let b = opens_focused(
        desk,
        "New Window's window",
        &a,
        &default_chord(Action::NewWindow)?,
    )?;
    ensure!(
        b.terminal != a.terminal,
        "typing went to window A's terminal {}, not New Window's",
        a.terminal
    );
    let seen = format!(
        "{} has the focus, typing reaches its terminal {} in {} round(s) (A: {}, terminal {}, {} round(s)), \
         started with token {:?}",
        b.id, b.terminal, b.rounds, a.id, a.terminal, a.rounds, b.token
    );
    w.b = Some(b);
    Ok(seen)
}

/// Case 2: New Tab in B (typing reaches the new tab), then Move Tab to New Window: the new window opens with a token,
/// has the focus, and typing reaches the moved tab's terminal.
fn move_tab_to_new_window_opens_focused(desk: &mut MutterDesk, w: &Windows) -> Result<String> {
    let b = need(w.b.as_ref(), "New Window's window")?;
    desk.press(&default_chord(Action::NewTab)?)?;
    // The new tab comes from the server after the key: until typing reaches it, it goes again.
    let deadline = Instant::now() + APPEAR;
    let tab = loop {
        let (t, _) = desk
            .typed_terminal(TYPED)
            .context("typing into B's new tab")?;
        if t != b.terminal {
            break t;
        }
        ensure!(
            Instant::now() < deadline,
            "typing still reaches B's first terminal {t} {APPEAR:?} after New Tab"
        );
    };
    let moved = opens_focused(
        desk,
        "Move Tab to New Window's window",
        &b,
        &parse_chord(MOVE_TAB_CHORD)?,
    )?;
    ensure!(
        moved.terminal == tab,
        "typing went to terminal {}, not the moved tab's {tab}",
        moved.terminal
    );
    Ok(format!(
        "{} has the focus, typing reaches the moved tab's terminal {tab} in {} round(s) (B: {}), started with \
         token {:?}",
        moved.id, moved.rounds, b.id, moved.token
    ))
}
