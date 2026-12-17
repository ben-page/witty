//! Keypad keys on a real X11 window, end to end: Jetty's window on Xvfb under Openbox, keys typed with XTEST, and
//! the bytes the program in the terminal reads. The desk is the raising test's: `x11` holds it, `sandbox` what it
//! shares with the Wayland desk.
//!
//! The sandbox's config gives one profile, whose command is a script the test writes before it opens each window:
//! the terminal in raw mode, the modes the case needs, then `cat` into a file of the case's own. The key tap
//! connects beside the window, so keys typed before it is ready go as the main keys; each case first taps a keypad
//! key until its keypad form arrives. The cases run in order on one desk, and Num Lock is off when the desk starts:
//!
//! 1. Application keypad mode (`ESC =`), Num Lock off: Keypad `+` sends `ESC O k`.
//! 2. The kitty protocol with flags 11 (disambiguate, event types, every key as an escape code), Num Lock on: Keypad
//!    5 down, the main 5 down, Keypad 5 up, the main 5 up give four events, each key with its own code (57404 and
//!    53), press and release (`:3`), and Num Lock's bit.
//! 3. The same terminal: Super+a carries Super's bit.
//! 4. The same terminal, Num Lock off: Ctrl+Alt+the main 5 is taken by its shortcut (Go to tab 5), so nothing of it
//!    reaches the program but the modifier keys' own events; Ctrl+Alt+Keypad 5 is Begin, fires no shortcut, and
//!    reaches the program as Begin with Ctrl and Alt.
//!
//! In the kitty protocol's mode the modifier keys are keys too: each press carries its own bit, each release has
//! lost it.
//!
//! The expected bytes are `jetty-vt`'s encoder's (its `keypad_keys`, `report_all_keys` and `event_types` tests).
//! Autorepeat is off on the desk, so a key held across a slow frame adds no repeat.
//!
//! The test is `#[ignore]`d: it needs Xvfb, openbox, dbus-run-session and lavapipe. `scripts/check-ignored.sh x11`
//! runs it (and first builds `jetty-server` and `jetty-keeper`, which the desk needs beside `jetty`). Run it with
//! `cargo test -p jetty-client-app --test x11_keys -- --ignored --nocapture`; it prints each case's result.
#![allow(clippy::expect_used)]

#[allow(
    dead_code,
    reason = "the raising test's desk: this test uses part of it"
)]
mod sandbox;
#[allow(
    dead_code,
    reason = "the raising test's desk: this test uses part of it"
)]
mod x11;

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use sandbox::{KEYSYM_ALT_L, KEYSYM_CONTROL_L, POLL};
use x11::{ACTIVATE, APPEAR, Wm, X11Desk};

/// Keypad `+`.
const KP_ADD: u32 = 0xffab;
/// Keypad 5's key, by its first level (Num Lock off).
const KP_BEGIN: u32 = 0xff9d;
const FIVE: u32 = 0x35;
const LETTER_A: u32 = 0x61;
const NUM_LOCK: u32 = 0xff7f;
const SUPER_L: u32 = 0xffeb;

/// Application keypad mode (DECKPAM).
const DECKPAM: &str = r"\033=";
/// The kitty protocol's flags 11 pushed: disambiguate (1), event types (2), every key as an escape code (8).
const KITTY_11: &str = r"\033[>11u";

/// How long one round of a case's first keys waits for its bytes before it types again.
const ROUND: Duration = Duration::from_secs(1);
/// How long a step's bytes may take to reach the program.
const STEP: Duration = Duration::from_secs(10);

#[test]
#[ignore = "needs Xvfb, openbox, dbus-run-session and lavapipe"]
fn keypad_keys_under_openbox() {
    let mut desk = match X11Desk::start(Wm::Openbox) {
        Ok(desk) => desk,
        Err(e) => panic!("the desk did not start: {e:#}"),
    };
    let results = cases(&mut desk);
    let mut report = String::new();
    let (mut passed, mut failed) = (0, 0);
    for (name, result) in &results {
        match result {
            Ok(()) => {
                passed += 1;
                let _ = writeln!(report, "{name}: ok");
            }
            Err(e) => {
                failed += 1;
                let _ = writeln!(report, "{name}: FAILED: {e:#}");
            }
        }
    }
    let _ = writeln!(report, "keypad keys: Passed: {passed}, Failed: {failed}");
    // Written straight to stderr, so the counts show in a passing run too.
    let _ = std::io::stderr().write_all(report.as_bytes());
    assert!(failed == 0, "{report}\n{}", desk.logs(60));
}

/// Runs the cases in order; a case whose window did not open fails the ones that need it.
fn cases(desk: &mut X11Desk) -> Vec<(&'static str, Result<()>)> {
    let mut results = Vec::new();
    if let Err(e) = setup(desk) {
        for name in [CASE_1, CASE_2, CASE_3, CASE_4] {
            results.push((name, Err(anyhow!("the setup: {e:#}"))));
        }
        return results;
    }
    let case = keypad_plus_in_application_mode(desk);
    results.push((CASE_1, let_go(desk, case)));
    let kitty = open_case(desk, "kitty", KITTY_11);
    match kitty {
        Ok(out) => {
            let case = held_twins_keep_their_own_codes(desk, &out);
            results.push((CASE_2, let_go(desk, case)));
            let case = super_carries_its_bit(desk, &out);
            results.push((CASE_3, let_go(desk, case)));
            let case = ctrl_alt_keypad_five_is_begin(desk, &out);
            results.push((CASE_4, let_go(desk, case)));
        }
        Err(e) => {
            for name in [CASE_2, CASE_3, CASE_4] {
                results.push((name, Err(anyhow!("its window: {e:#}"))));
            }
        }
    }
    results
}

/// After a failed case, lets go of every key the cases hold down, so the next case starts with none down (the X
/// server ignores the release of a key that is up). Returns the case's result.
fn let_go(desk: &X11Desk, case: Result<()>) -> Result<()> {
    if case.is_err() {
        for sym in [
            KP_BEGIN,
            FIVE,
            LETTER_A,
            SUPER_L,
            KEYSYM_CONTROL_L,
            KEYSYM_ALT_L,
        ] {
            let _ = desk.key_up(sym);
        }
    }
    case
}

const CASE_1: &str = "1 keypad + in application keypad mode";
const CASE_2: &str = "2 keypad 5 and the main 5 held together";
const CASE_3: &str = "3 super+a";
const CASE_4: &str = "4 ctrl+alt+keypad 5 with num lock off";

/// The config: one profile, which runs the script [`open_case`] writes. Autorepeat off.
fn setup(desk: &X11Desk) -> Result<()> {
    let script = desk.dir().join("keys.sh");
    desk.write_config(&format!(
        "[[profiles]]\nname = \"keys\"\ncommand = [\"/bin/sh\", \"{}\"]\n",
        script.display()
    ))?;
    desk.no_autorepeat()
}

/// Writes the profile's script (raw mode, `modes` printed, then `cat` into `<sandbox>/<name>.out`), opens a window,
/// waits for it to be active and for `cat` to run. Returns the output file.
fn open_case(desk: &mut X11Desk, name: &str, modes: &str) -> Result<PathBuf> {
    let out = desk.dir().join(format!("{name}.out"));
    let script = format!(
        "stty raw -echo\nprintf '{modes}'\nexec cat > '{}'\n",
        out.display()
    );
    // A new file renamed over the old: a shell still reading the old one is not disturbed.
    let next = desk.dir().join("keys.sh.next");
    fs::write(&next, script).context("the profile's script")?;
    fs::rename(&next, desk.dir().join("keys.sh")).context("the profile's script")?;
    let win = desk.open(&format!("window-{name}"), &["--new-workspace"])?;
    desk.wait_active(
        &format!("the {name} window to be active"),
        win.xid,
        ACTIVATE,
    )?;
    desk.wait_for(
        &format!("the {name} terminal's cat to start"),
        APPEAR,
        |_| Ok(out.exists().then_some(())),
    )?;
    Ok(out)
}

/// The bytes in `out`; none before `cat` opened it.
fn read(out: &Path) -> Vec<u8> {
    fs::read(out).unwrap_or_default()
}

/// Taps `sym` until one tap gives exactly `keypad` (its keypad form): the key tap is then connected, and nothing
/// typed before is still on its way. A tap that gives `main` (the form without the tap) types again at once; any
/// other bytes, after [`ROUND`]. At most [`APPEAR`] in all.
fn prime(desk: &X11Desk, out: &Path, sym: u32, keypad: &[u8], main: &[u8]) -> Result<()> {
    let deadline = Instant::now() + APPEAR;
    loop {
        let from = read(out).len();
        desk.key_down(sym)?;
        desk.key_up(sym)?;
        let round = Instant::now() + ROUND;
        loop {
            let bytes = read(out);
            let new = bytes.get(from..).unwrap_or_default();
            if new == keypad {
                return Ok(());
            }
            if new == main || Instant::now() >= round {
                break;
            }
            std::thread::sleep(POLL);
        }
        ensure!(
            Instant::now() < deadline,
            "no tap of keysym {sym:#x} gave its keypad form {} within {APPEAR:?}; the program's last bytes: {}",
            shown(keypad),
            shown(last(&read(out)))
        );
    }
}

/// Waits until the bytes `out` got from offset `from` on are `want`; fails at once when they cannot become `want`.
/// Returns the offset after them.
fn expect(desk: &X11Desk, what: &str, out: &Path, from: usize, want: &[u8]) -> Result<usize> {
    desk.wait_for(what, STEP, |_| {
        let bytes = read(out);
        let new = bytes.get(from..).unwrap_or_default();
        if new == want {
            return Ok(Some(()));
        }
        if !want.starts_with(new) {
            bail!(
                "{what}: the program read {}, wanted {}",
                shown(new),
                shown(want)
            );
        }
        Ok(None)
    })
    .with_context(|| {
        let bytes = read(out);
        format!(
            "the program read {}",
            shown(bytes.get(from..).unwrap_or_default())
        )
    })?;
    Ok(from + want.len())
}

/// The last 256 bytes of `bytes`, at most.
fn last(bytes: &[u8]) -> &[u8] {
    &bytes[bytes.len().saturating_sub(256)..]
}

/// `bytes` quoted, with escapes for what is not printable ASCII.
fn shown(bytes: &[u8]) -> String {
    format!("\"{}\"", bytes.escape_ascii())
}

/// Case 1: Keypad `+` in application keypad mode with Num Lock off sends `ESC O k`.
fn keypad_plus_in_application_mode(desk: &mut X11Desk) -> Result<()> {
    let out = open_case(desk, "deckpam", DECKPAM)?;
    prime(desk, &out, KP_ADD, b"\x1bOk", b"+")?;
    let from = read(&out).len();
    desk.key_down(KP_ADD)?;
    desk.key_up(KP_ADD)?;
    expect(desk, "keypad + once more", &out, from, b"\x1bOk")?;
    Ok(())
}

/// Case 2: Keypad 5 and the main 5 held together, Num Lock on: each its own press and release, in order.
fn held_twins_keep_their_own_codes(desk: &X11Desk, out: &Path) -> Result<()> {
    desk.key_down(NUM_LOCK)?;
    desk.key_up(NUM_LOCK)?;
    prime(
        desk,
        out,
        KP_BEGIN,
        b"\x1b[57404;129u\x1b[57404;129:3u",
        b"\x1b[53u\x1b[53;1:3u",
    )?;
    let from = read(out).len();
    desk.key_down(KP_BEGIN)?;
    let from = expect(desk, "keypad 5 down", out, from, b"\x1b[57404;129u")?;
    desk.key_down(FIVE)?;
    let from = expect(desk, "the main 5 down", out, from, b"\x1b[53;129u")?;
    desk.key_up(KP_BEGIN)?;
    let from = expect(desk, "keypad 5 up", out, from, b"\x1b[57404;129:3u")?;
    desk.key_up(FIVE)?;
    expect(desk, "the main 5 up", out, from, b"\x1b[53;129:3u")?;
    Ok(())
}

/// Case 3: Super+a, Num Lock still on: `a` with Super's bit (8) and Num Lock's (128), between Super's own press
/// (57444) and release. Each key waits for the one before to reach the program: a key that is not a keypad key or a
/// main twin takes Super from the tap's state at its frame, which a release in the same frame has already changed.
fn super_carries_its_bit(desk: &X11Desk, out: &Path) -> Result<()> {
    let from = read(out).len();
    desk.key_down(SUPER_L)?;
    let from = expect(desk, "super down", out, from, b"\x1b[57444;137u")?;
    desk.key_down(LETTER_A)?;
    let from = expect(desk, "a down", out, from, b"\x1b[97;137u")?;
    desk.key_up(LETTER_A)?;
    let from = expect(desk, "a up", out, from, b"\x1b[97;137:3u")?;
    desk.key_up(SUPER_L)?;
    expect(desk, "super up", out, from, b"\x1b[57444;129:3u")?;
    Ok(())
}

/// Case 4: Num Lock off; Ctrl+Alt+the main 5 is taken by its shortcut (Go to Tab 5), and no byte of it reaches the
/// program; Ctrl+Alt+Keypad 5 is Begin, fires nothing, and reaches it as Begin with Ctrl and Alt (`CSI 1 ; 7 E`,
/// then its release), between Ctrl's (57442) and Alt's (57443) presses and their releases.
fn ctrl_alt_keypad_five_is_begin(desk: &X11Desk, out: &Path) -> Result<()> {
    desk.key_down(NUM_LOCK)?;
    desk.key_up(NUM_LOCK)?;
    prime(
        desk,
        out,
        KP_BEGIN,
        b"\x1b[E\x1b[1;1:3E",
        b"\x1b[53u\x1b[53;1:3u",
    )?;
    let from = read(out).len();
    desk.key_down(KEYSYM_CONTROL_L)?;
    desk.key_down(KEYSYM_ALT_L)?;
    desk.key_down(FIVE)?;
    desk.key_up(FIVE)?;
    desk.key_down(KP_BEGIN)?;
    desk.key_up(KP_BEGIN)?;
    desk.key_up(KEYSYM_ALT_L)?;
    desk.key_up(KEYSYM_CONTROL_L)?;
    expect(
        desk,
        "ctrl+alt+5, then ctrl+alt+keypad 5",
        out,
        from,
        b"\x1b[57442;5u\x1b[57443;7u\x1b[1;7E\x1b[1;7:3E\x1b[57443;5:3u\x1b[57442;1:3u",
    )?;
    Ok(())
}
