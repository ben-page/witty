//! The integration scripts in real bash, zsh and fish, each with a temporary
//! `HOME` (the user's own dotfiles are never read or touched).
#![allow(clippy::expect_used)]

mod common;

use common::screen;
use common::shell::{STEP, command_lines, launch, launch_args, launch_with, str_of};
use std::path::PathBuf;
use witty_core::{MarkKind, ShellMark};
use witty_term::TermEvent;

#[test]
fn bash_reports_commands_exit_codes_and_cwd() {
    let mut sh = launch("bash", &[(".bashrc", "PS1='$ '\n")], true);
    sh.wait_prompt();
    let target: PathBuf = sh.path().join("a b").join("é%;");
    std::fs::create_dir_all(&target).expect("mkdir target");
    let cd = format!("cd \"{}\"", str_of(&target));
    let ev = sh.run(&cd);
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandLine(cd.clone()))),
        "{ev:?}"
    );
    // The script reports `$HOSTNAME`, which names this machine.
    let host = witty_platform::host_name();
    assert!(
        sh.seen
            .iter()
            .any(|e| matches!(e, TermEvent::Cwd { host: h, path }
            if path == str_of(&target)
                && witty_term::is_local_host(h, host.as_deref()))),
        "{:?}",
        sh.seen
    );

    let ev = sh.run("false");
    for kind in [
        MarkKind::CommandLine("false".into()),
        MarkKind::CommandStart,
        MarkKind::CommandEnd { exit: Some(1) },
        MarkKind::PromptStart,
    ] {
        assert!(
            ev.contains(&sh.authentic(kind.clone())),
            "{kind:?} in {ev:?}"
        );
    }
    // E comes before C, and D after C.
    let pos = |k: MarkKind| ev.iter().position(|e| *e == sh.authentic(k.clone()));
    assert!(pos(MarkKind::CommandLine("false".into())) < pos(MarkKind::CommandStart));
    assert!(pos(MarkKind::CommandStart) < pos(MarkKind::CommandEnd { exit: Some(1) }));
}

#[test]
fn bash_keeps_user_prompt_command_and_status() {
    let rc = "PROMPT_COMMAND='echo PC-RAN'\nPS1='[$?]\\$ '\nalias jj='echo RC-OK'\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    let ev = sh.run("jj");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandEnd { exit: Some(0) })));
    sh.wait_line("RC-OK");
    let ev = sh.run("false");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandEnd { exit: Some(1) })));
    sh.wait_line("PC-RAN");
    sh.wait_text("[1]$");
}

#[test]
fn bash_ignorespace_never_reports_the_previous_command() {
    let rc = "HISTCONTROL=ignorespace\nPS1='$ '\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    let ev = sh.run("echo a");
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandLine("echo a".into()))),
        "{ev:?}"
    );
    // A subshell line goes into history without the DEBUG trap firing in
    // the shell itself, so it gets no marks; it must not be reported later.
    let from = sh.seen.len();
    sh.h.io.write(b"(true)\r".to_vec());
    sh.wait_event("the prompt after (true)", from, STEP, |s, e| {
        s.is_authentic(e, |k| *k == MarkKind::PromptStart)
    });
    let ev = sh.run(" echo b");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandStart)), "{ev:?}");
    assert!(
        !ev.iter().any(|e| matches!(
            e,
            TermEvent::Shell(ShellMark {
                kind: MarkKind::CommandLine(_),
                ..
            })
        )),
        "{ev:?}"
    );
}

#[test]
fn bash_children_do_not_inherit_the_nonce() {
    let mut sh = launch("bash", &[(".bashrc", "PS1='$ '\n")], true);
    sh.wait_prompt();
    sh.run("env | grep -c WITTY_SHELL_INTEGRATION_NONCE");
    sh.wait_line("0");
}

#[test]
fn zsh_reports_commands_and_restores_zdotdir() {
    let rc = "PS1='%# '\nalias jj='echo RC-OK'\n";
    let mut sh = launch("zsh", &[(".zshrc", rc)], true);
    sh.wait_prompt();
    sh.run("jj");
    sh.wait_line("RC-OK");
    sh.run("print -r -- ${ZDOTDIR-unset}");
    sh.wait_line("unset");
    let ev = sh.run("false");
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandLine("false".into()))),
        "{ev:?}"
    );
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandEnd { exit: Some(1) })),
        "{ev:?}"
    );
}

#[test]
fn fish_reports_commands_and_restores_xdg_data_dirs() {
    let mut sh = launch("fish", &[(".config/fish/config.fish", "")], true);
    sh.wait_prompt();
    // Without other configuration this is `1` (unset stays unset). A system
    // `vendor_conf.d` (such as flatpak's) may set XDG_DATA_DIRS in every
    // fish, so compare with a fish that never had the integration dir.
    // `string join` fails when it is unset; the script does not.
    let show = "set -q XDG_DATA_DIRS; echo $status; string join : -- $XDG_DATA_DIRS; or true";
    let want = sh.baseline(show);
    assert!(!want.contains("si/fish"), "{want}");
    let want = want.replace('\n', " ");
    sh.run(&format!(
        "if test (begin; {show}; end | string join ' ') = '{want}'; echo SAME; else; echo DIFFERENT; end"
    ));
    sh.wait_line("SAME");
    sh.run("set -q WITTY_FISH_XDG_DATA_DIR WITTY_FISH_XDG_DATA_DIRS_UNSET WITTY_SHELL_INTEGRATION_NONCE; echo $status");
    sh.wait_line("3");
    let ev = sh.run("false");
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandLine("false".into()))),
        "{ev:?}"
    );
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandEnd { exit: Some(1) })),
        "{ev:?}"
    );
}

#[test]
fn bash_chains_an_existing_debug_trap_under_set_u() {
    // The user's trap marks the probe command before it runs; the probe's
    // own expansion then shows whether the trap saw it.
    let rc = "set -u\nPS1='$ '\ntrap '[[ $BASH_COMMAND == \"echo probe\"* ]] && SEEN=yes' DEBUG\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    let ev = sh.run("echo probe ${SEEN-no}");
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandLine("echo probe ${SEEN-no}".into()))),
        "{ev:?}"
    );
    sh.wait_line("probe yes");
    let ev = sh.run("false");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandEnd { exit: Some(1) })));
    let screen = screen(&*sh.h.io);
    assert!(!screen.contains("unbound"), "{screen}");
}

#[test]
fn bash_survives_set_e() {
    // Commands that leave $? non-zero without tripping errexit must not
    // make the integration's own hooks trip it (with and without a user
    // DEBUG trap to chain).
    for trap in ["", "trap 'true' DEBUG\n"] {
        let rc = format!("set -e\nPS1='[$?]$ '\n{trap}");
        let mut sh = launch("bash", &[(".bashrc", &rc)], true);
        sh.wait_prompt();
        for line in ["[[ -f nofile ]] && cat nofile", "! true"] {
            let ev = sh.run(line);
            assert!(
                ev.contains(&sh.authentic(MarkKind::CommandEnd { exit: Some(1) })),
                "{trap:?} {line:?}: {ev:?}"
            );
        }
        sh.wait_text("[1]$");
        sh.run("echo alive");
        sh.wait_line("alive");
    }
}

/// Two empty lines must mark no command; then `true` marks exactly one
/// start and a clean end, both authentic.
fn assert_empty_prompts_are_not_commands(rc: &str) {
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    for _ in 0..2 {
        let from = sh.seen.len();
        sh.h.io.write(b"\r".to_vec());
        let prompt = sh.wait_event("the prompt after an empty line", from, STEP, |s, e| {
            s.is_authentic(e, |k| *k == MarkKind::PromptStart)
        });
        let ev = &sh.seen[from..=prompt];
        assert!(
            !ev.iter()
                .any(|e| sh.is_authentic(e, |k| *k == MarkKind::CommandStart)),
            "an empty line marked a command: {ev:?}"
        );
    }
    let ev = sh.run("true");
    let starts = ev
        .iter()
        .filter(|e| **e == sh.authentic(MarkKind::CommandStart))
        .count();
    assert_eq!(starts, 1, "{ev:?}");
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandEnd { exit: Some(0) })),
        "{ev:?}"
    );
}

#[test]
fn bash_extdebug_prompt_is_not_a_command() {
    assert_empty_prompts_are_not_commands("shopt -s extdebug\n");
}

#[test]
fn bash_set_t_prompt_is_not_a_command() {
    assert_empty_prompts_are_not_commands("set -T\n");
}

#[test]
fn bash_extdebug_skipping_trap_does_not_hang() {
    // Under extdebug a non-zero DEBUG trap skips the command: the script
    // chains the user's trap, so `echo alive` is skipped (never printed) and
    // the shell reaches its next prompt. (`set -e` plus a failing user trap
    // ends bash itself, with or without Witty, so the errexit half is covered
    // by `bash_survives_set_e`.)
    let rc = "shopt -s extdebug\ntrap '[[ $BASH_COMMAND != \"echo alive\"* ]]' DEBUG\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    sh.run("echo alive");
    let shown = screen(&*sh.h.io);
    assert!(
        !shown.lines().any(|l| l.trim_end() == "alive"),
        "the trap skipped the command: {shown}"
    );
}

#[test]
fn bash_bind_x_is_not_a_command() {
    // A `bind -x` binding (fzf's Ctrl-R/Ctrl-T) runs at the prompt; it must
    // not mark a command, and the line typed after it must get its own E and C.
    let rc = "PS1='$ '\nbind -x '\"\\C-t\": BOUND=yes'\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    let line = "echo hi ${BOUND-no}";
    let from = sh.seen.len();
    sh.h.io.write(format!("\x14{line}\r").into_bytes());
    let end = sh.wait_event("the end of the line", from, STEP, |s, e| {
        s.is_authentic(e, |k| matches!(k, MarkKind::CommandEnd { .. }))
    });
    sh.wait_line("hi yes");
    let ev = &sh.seen[from..=end];
    let starts: Vec<usize> = (0..ev.len())
        .filter(|&i| ev[i] == sh.authentic(MarkKind::CommandStart))
        .collect();
    assert_eq!(starts.len(), 1, "{ev:?}");
    let text = ev
        .iter()
        .position(|e| *e == sh.authentic(MarkKind::CommandLine(line.into())));
    assert!(text.is_some_and(|t| t < starts[0]), "{ev:?}");
}

#[test]
fn bash_history_baseline_follows_the_users_prompt_command() {
    // The shared-history idiom reads other sessions' lines into history
    // from PROMPT_COMMAND; an ignored line typed next must not be reported
    // as one of them.
    let rc = "HISTCONTROL=ignorespace\nPS1='$ '\n\
              PROMPT_COMMAND='echo from-other-session >> \"$HISTFILE\"; history -n'\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    let ev = sh.run(" echo secret");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandStart)), "{ev:?}");
    assert!(
        !ev.iter().any(|e| matches!(
            e,
            TermEvent::Shell(ShellMark {
                kind: MarkKind::CommandLine(_),
                ..
            })
        )),
        "{ev:?}"
    );
}

// Model bash-preexec's hook order without requiring the framework. It
// runs precmd before the user's history import. Its delayed installer
// arms the DEBUG trap for the next command, which must be the user's.
fn check_bash_preexec_history(set_prompt: &str) {
    let hooks = r#"
set -u
unset PROMPT_COMMAND
bash_preexec_imported=defined
__bp_install_string=arm
HISTIGNORE='echo private'
PS1='[$?]$ '
before_prompt() { for hook in "${precmd_functions[@]}"; do "$hook"; done; }
import_line() { echo from-other-session >> "$HISTFILE"; history -n; }
arm() { armed=1; }
on_command() {
    if [[ -n ${armed-} ]]; then
        armed=
        for hook in "${preexec_functions[@]}"; do "$hook"; done
    fi
}
trap on_command DEBUG
"#;
    let rc = format!("{hooks}{set_prompt}\n");
    let mut sh = launch("bash", &[(".bashrc", &rc)], true);
    sh.wait_prompt();
    let ev = sh.run("false");
    assert_eq!(command_lines(&ev, &sh.nonce), ["false"], "{ev:?}");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandEnd { exit: Some(1) })));
    sh.wait_text("[1]$");
    let ev = sh.run("echo private");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandStart)), "{ev:?}");
    assert!(command_lines(&ev, &sh.nonce).is_empty(), "{ev:?}");
    sh.wait_line("private");
    let ev = sh.run("echo visible");
    assert_eq!(command_lines(&ev, &sh.nonce), ["echo visible"], "{ev:?}");
}

#[test]
fn bash_preexec_baseline_follows_the_users_prompt_command() {
    check_bash_preexec_history("PROMPT_COMMAND='before_prompt; import_line\narm'");
}

#[test]
fn bash_preexec_baseline_follows_separate_prompt_commands() {
    // Bash 4.4 to 5.0 run separate commands as lines of a scalar.
    check_bash_preexec_history(
        r"if (( BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1) )); then
    PROMPT_COMMAND=(before_prompt import_line arm)
else
    PROMPT_COMMAND=$'before_prompt\nimport_line\narm'
fi",
    );
}

#[test]
fn bash_startup_files_do_not_see_the_nonce() {
    // Whatever .bashrc starts (exec tmux, keychain) must not inherit it.
    let rc = "env > \"$HOME/rc-env\"\nPS1='$ '\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], true);
    sh.wait_prompt();
    let env = std::fs::read_to_string(sh.path().join("home/rc-env")).expect("rc-env");
    assert!(env.contains("WITTY_SHELL_INTEGRATION_DIR="), "{env}");
    assert!(!env.contains("WITTY_SHELL_INTEGRATION_NONCE"), "{env}");
}

#[test]
fn zsh_keeps_a_zdotdir_setup_and_nounset() {
    let rc =
        "setopt nounset\nPS1='%# '\nalias jj='echo ZRC-OK'\nprecmd() { print -r -- \"P=$?\" }\n";
    let mut sh = launch_with(
        "zsh",
        &[
            (".config/zsh/.zshenv", "export FROM_ZSHENV=yes\n"),
            (".config/zsh/.zshrc", rc),
        ],
        true,
        &[("ZDOTDIR", "~/.config/zsh")],
    );
    sh.wait_prompt();
    sh.run("jj");
    sh.wait_line("ZRC-OK");
    let ev = sh.run("false");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandEnd { exit: Some(1) })));
    // The user's own precmd still sees the command's status.
    sh.wait_line("P=1");
    let want = format!("{}/home/.config/zsh", str_of(sh.path()));
    sh.run("print -r -- Z=$ZDOTDIR E=$FROM_ZSHENV ${+WITTY_ZSH_ZDOTDIR}");
    sh.wait_line(&format!("Z={want} E=yes 0"));
    let screen = screen(&*sh.h.io);
    assert!(!screen.contains("parameter not set"), "{screen}");
}

/// Whether `ev` holds a command-line (E) mark carrying `nonce` (fish also
/// sends its own, without one).
fn has_command_line(ev: &[TermEvent], nonce: &str) -> bool {
    ev.iter().any(|e| {
        matches!(
            e,
            TermEvent::Shell(ShellMark {
                kind: MarkKind::CommandLine(_),
                nonce: Some(n),
            }) if n == nonce
        )
    })
}

#[test]
fn zsh_hist_ignore_space_is_not_reported() {
    // The user kept the line out of history on purpose.
    let rc = "setopt hist_ignore_space\nPS1='%# '\n";
    let mut sh = launch("zsh", &[(".zshrc", rc)], true);
    sh.wait_prompt();
    let ev = sh.run(" echo secret-pw");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandStart)), "{ev:?}");
    assert!(!has_command_line(&ev, &sh.nonce), "{ev:?}");
    let ev = sh.run("echo kept");
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandLine("echo kept".into()))),
        "{ev:?}"
    );
}

#[test]
fn fish_leading_space_is_not_reported() {
    // fish keeps a line that starts with a space out of history.
    let mut sh = launch("fish", &[(".config/fish/config.fish", "")], true);
    sh.wait_prompt();
    let ev = sh.run(" echo secret-pw");
    assert!(ev.contains(&sh.authentic(MarkKind::CommandStart)), "{ev:?}");
    assert!(!has_command_line(&ev, &sh.nonce), "{ev:?}");
    let ev = sh.run("echo kept");
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandLine("echo kept".into()))),
        "{ev:?}"
    );
}

#[test]
fn zsh_children_do_not_inherit_the_nonce() {
    // Under `setopt allexport` in the user's .zshenv every assignment after
    // it is exported, the integration's own shell variables included.
    for zshenv in ["", "setopt allexport\n"] {
        let files = [(".zshenv", zshenv), (".zshrc", "PS1='%# '\n")];
        let mut sh = launch("zsh", &files, true);
        sh.wait_prompt();
        let nonce = sh.nonce.clone();
        sh.run(&format!("print -r -- N=$(env | grep -c {nonce})"));
        sh.wait_screen("the count", |s| s.lines().any(|l| l.starts_with("N=")));
        let screen = screen(&*sh.h.io);
        assert!(
            screen.lines().any(|l| l.trim_end() == "N=0"),
            ".zshenv {zshenv:?}: {screen}"
        );
    }
}

#[test]
fn zsh_startup_files_do_not_see_the_nonce() {
    // Whatever .zshenv or .zshrc starts must not inherit it.
    let files = [
        (".zshenv", "env > \"$HOME/zshenv-env\"\n"),
        (".zshrc", "env > \"$HOME/zshrc-env\"\nPS1='%# '\n"),
    ];
    let mut sh = launch("zsh", &files, true);
    sh.wait_prompt();
    for file in ["zshenv-env", "zshrc-env"] {
        let env = std::fs::read_to_string(sh.path().join("home").join(file)).expect(file);
        assert!(
            env.contains("WITTY_SHELL_INTEGRATION_DIR="),
            "{file}: {env}"
        );
        assert!(!env.contains(&sh.nonce), "{file} saw the nonce: {env}");
    }
}

#[test]
fn integration_off_leaves_bash_untouched() {
    let rc = "PS1='RDY$ '\nalias jj='echo RC-OK'\n";
    let mut sh = launch("bash", &[(".bashrc", rc)], false);
    sh.wait_text("RDY$");
    sh.h.io.write(b"jj\r".to_vec());
    sh.wait_line("RC-OK");
    sh.h.io.write(b"false\r".to_vec());
    sh.wait_screen("a third prompt", |s| s.matches("RDY$").count() >= 3);
    while let Ok(ev) = sh.h.events.try_recv() {
        sh.seen.extend(ev);
    }
    assert!(
        !sh.seen
            .iter()
            .any(|e| matches!(e, TermEvent::Shell(m) if m.nonce.is_some())),
        "{:?}",
        sh.seen
    );
}

#[test]
fn bash_login_path_hides_the_nonce() {
    // `bash -l` reads ~/.bash_profile (not ~/.bashrc), with the nonce
    // already out of the environment.
    let profile =
        "echo \"${WITTY_SHELL_INTEGRATION_NONCE-unset}\" > \"$HOME/profile-nonce\"\nPS1='$ '\n";
    let files = [
        (".bash_profile", profile),
        (".bashrc", "echo bashrc-ran > \"$HOME/bashrc-ran\"\n"),
    ];
    let mut sh = launch_args("bash", &["-l"], &files, true, &[]);
    sh.wait_prompt();
    let seen =
        std::fs::read_to_string(sh.path().join("home/profile-nonce")).expect("profile-nonce");
    assert_eq!(seen.trim_end(), "unset");
    assert!(!sh.path().join("home/bashrc-ran").exists());
    let ev = sh.run("false");
    assert_eq!(command_lines(&ev, &sh.nonce), ["false"], "{ev:?}");
    assert!(
        ev.contains(&sh.authentic(MarkKind::CommandEnd { exit: Some(1) })),
        "{ev:?}"
    );
}
