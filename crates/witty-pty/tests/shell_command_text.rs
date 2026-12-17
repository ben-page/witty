//! What the command-line (E) mark carries, in real bash, zsh and fish.
#![allow(clippy::expect_used)]

mod common;

use common::shell::{Shell, command_lines, launch};
use witty_core::MarkKind;

#[test]
fn bash_ignoredups_reports_a_repeated_command() {
    let rc = "HISTCONTROL=ignoredups\nPS1='$ '\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    for _ in 0..2 {
        let ev = sh.run("echo hi");
        assert_eq!(command_lines(&ev, &sh.nonce), ["echo hi"], "{ev:?}");
    }
}

#[test]
fn bash_erasedups_reports_a_repeated_command() {
    // erasedups drops the older copy, so the history number stays put even
    // when the repeat is not of the line right before it.
    let rc = "HISTCONTROL=erasedups\nPS1='$ '\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    for line in ["echo a", "echo b", "echo a", "echo a"] {
        let ev = sh.run(line);
        assert_eq!(command_lines(&ev, &sh.nonce), [line], "{ev:?}");
    }
}

#[test]
fn bash_ignoreboth_never_reports_a_leading_space_repeat() {
    // A leading-space line leaves the history number unchanged just as a
    // repeat does; under ignorespace the two can't be told apart.
    let rc = "HISTCONTROL=ignoreboth\nPS1='$ '\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    let ev = sh.run("echo hi");
    assert_eq!(command_lines(&ev, &sh.nonce), ["echo hi"], "{ev:?}");
    let ev = sh.run(" echo hi");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandStart)), "{ev:?}");
    assert_eq!(command_lines(&ev, &sh.nonce), [] as [&str; 0], "{ev:?}");
}

#[test]
fn bash_ignoredups_never_reports_a_longer_previous_command() {
    // HISTIGNORE keeps `echo` out of history, and it is only the start of
    // the newest entry's first command: it is not a repeat.
    let rc = "HISTCONTROL=ignoredups\nHISTIGNORE=echo\nPS1='$ '\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    let ev = sh.run("echo hi");
    assert_eq!(command_lines(&ev, &sh.nonce), ["echo hi"], "{ev:?}");
    let ev = sh.run("echo");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandStart)), "{ev:?}");
    assert_eq!(command_lines(&ev, &sh.nonce), [] as [&str; 0], "{ev:?}");
}

#[test]
fn bash_without_ignoredups_never_reports_an_unsaved_line() {
    // Without a dups setting an unchanged history number means the line
    // was kept out (here by HISTIGNORE), even when it begins the newest
    // entry.
    let rc = "HISTCONTROL=\nHISTIGNORE=echo\nPS1='$ '\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    let ev = sh.run("echo; true");
    assert_eq!(command_lines(&ev, &sh.nonce), ["echo; true"], "{ev:?}");
    let ev = sh.run("echo");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandStart)), "{ev:?}");
    assert_eq!(command_lines(&ev, &sh.nonce), [] as [&str; 0], "{ev:?}");
}

#[test]
fn bash_ignoredups_never_reports_a_histignore_line() {
    // HISTIGNORE keeps the second line out of history; it begins with the
    // newest entry, but the user did not run that entry again.
    let rc = "HISTCONTROL=ignoredups\nHISTIGNORE='*secret*'\nPS1='$ '\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    let ev = sh.run("true");
    assert_eq!(command_lines(&ev, &sh.nonce), ["true"], "{ev:?}");
    let ev = sh.run("true && echo secret");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandStart)), "{ev:?}");
    assert_eq!(command_lines(&ev, &sh.nonce), [] as [&str; 0], "{ev:?}");
}

#[test]
fn bash_ignoredups_with_history_off_never_reports_a_repeat() {
    // With history off nothing is added, so an unchanged number says
    // nothing about the line typed; the newest entry is the loaded file's.
    let rc = "HISTCONTROL=ignoredups\nset +o history\nPS1='$ '\n";
    let files = [(".bashrc", rc), (".history", "ls; true\n")];
    let mut sh = launch("bash", &files, true);
    sh.wait_prompt();
    for _ in 0..2 {
        let ev = sh.run("ls");
        assert!(ev.contains(&sh.authentic(MarkKind::CommandStart)), "{ev:?}");
        assert_eq!(command_lines(&ev, &sh.nonce), [] as [&str; 0], "{ev:?}");
    }
}

/// A two-line `for` loop holding `\`, `;`, a newline and a control
/// character escape in `shell`'s syntax.
fn escapes_line(shell: &str) -> &'static str {
    match shell {
        "fish" => "for i in 1\necho 'a\\b;c' \\x01; end",
        _ => "for i in 1\ndo echo 'a\\b;c' $'\\x01'; done",
    }
}

/// Runs [`escapes_line`] in `sh` and checks the E text is the line typed.
fn check_escapes_round_trip(mut sh: Shell, shell: &str) {
    sh.wait_prompt();
    let line = escapes_line(shell);
    let ev = sh.run(line);
    assert_eq!(command_lines(&ev, &sh.nonce), [line], "{ev:?}");
}

#[test]
fn bash_e_text_round_trips_escapes() {
    // lithist keeps the loop's newline in history (cmdhist alone joins
    // the lines with `;`).
    let rc = "shopt -s lithist\nPS1='$ '\nPS2='> '\n";
    check_escapes_round_trip(launch("bash", &[(".bashrc", rc)], true), "bash");
}

#[test]
fn zsh_e_text_round_trips_escapes() {
    let rc = "PS1='%# '\nPS2='> '\n";
    check_escapes_round_trip(launch("zsh", &[(".zshrc", rc)], true), "zsh");
}

#[test]
fn fish_e_text_round_trips_escapes() {
    let files = [(".config/fish/config.fish", "")];
    check_escapes_round_trip(launch("fish", &files, true), "fish");
}

/// `true; false && true` gives exactly one E (the whole line) and one C.
fn check_multi_command_line(mut sh: Shell) {
    sh.wait_prompt();
    let line = "true; false && true";
    let ev = sh.run(line);
    assert_eq!(command_lines(&ev, &sh.nonce), [line], "{ev:?}");
    let starts = ev
        .iter()
        .filter(|e| **e == sh.authentic(MarkKind::CommandStart))
        .count();
    assert_eq!(starts, 1, "{ev:?}");
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandEnd { exit: Some(1) })),
        "{ev:?}"
    );
}

#[test]
fn bash_multi_command_line_is_one_command() {
    check_multi_command_line(launch("bash", &[(".bashrc", "PS1='$ '\n")], true));
}

#[test]
fn zsh_multi_command_line_is_one_command() {
    check_multi_command_line(launch("zsh", &[(".zshrc", "PS1='%# '\n")], true));
}

#[test]
fn fish_multi_command_line_is_one_command() {
    let files = [(".config/fish/config.fish", "")];
    check_multi_command_line(launch("fish", &files, true));
}

/// The command text the tests below expect: `: a`, then the control bytes 01, 1b, 07 and 7f, each
/// between letters.
const CONTROL_E_TEXT: &str = ": a\u{1}b\u{1b}c\u{7}d\u{7f}e";

/// Types `: a` and each control byte after the shell's quoted-insert (`^V`), so the line holds real
/// control bytes; `:` runs nothing that would echo them to the terminal.
///
/// The tty takes `^V` for itself until the line editor has set it up, and the editor does that before it
/// draws the prompt: so the test waits for `prompt` on screen, not only for the prompt mark.
fn check_typed_control_bytes(mut sh: Shell, prompt: &str) {
    sh.wait_prompt();
    sh.wait_line(prompt);
    let typed = ": a\x16\x01b\x16\x1bc\x16\x07d\x16\x7fe";
    let ev = sh.run_typed(typed, "a line with control bytes");
    assert_eq!(command_lines(&ev, &sh.nonce), [CONTROL_E_TEXT], "{ev:?}");
}

#[test]
fn bash_e_text_carries_typed_control_bytes() {
    check_typed_control_bytes(launch("bash", &[(".bashrc", "PS1='$ '\n")], true), "$");
}

#[test]
fn zsh_e_text_carries_typed_control_bytes() {
    check_typed_control_bytes(launch("zsh", &[(".zshrc", "PS1='%% '\n")], true), "%");
}

#[test]
fn fish_e_text_carries_typed_control_bytes() {
    // Fish has no quoted-insert a test can lean on, so a key inserts the same bytes (fish 4.9 reads
    // `ctrl-x` in `bind`; ctrl-x is the byte 0x18).
    let config = "bind ctrl-x 'commandline -i -- a\\x01b\\x1bc\\x07d\\x7fe'\n";
    let files = [(".config/fish/config.fish", config)];
    let mut sh = launch("fish", &files, true);
    // Safe to type at the prompt mark: ctrl-x (0x18) is no tty special character, so fish's reader takes it
    // once it is up; bash and zsh wait for the drawn prompt because the tty's LNEXT swallows ^V until then.
    sh.wait_prompt();
    let ev = sh.run_typed(": \x18", "a line with control bytes");
    assert_eq!(command_lines(&ev, &sh.nonce), [CONTROL_E_TEXT], "{ev:?}");
}
