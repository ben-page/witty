//! A stored yes, and what is there at the next start.

use std::fs;

use witty_core::{ConsentChoiceCore, ConsentState, MessagingAnswer, ServerEntry};

use super::rig::*;
use super::vendors::*;

/// What differs from what would be set up today.
type Differs = fn(&mut MessagingAnswer);

const DIFFERS: [(&str, Differs); 3] = [
    ("another program", |a| {
        let entry = a.set_up.as_mut().unwrap();
        entry.command[0] = "/old/witty-server".into();
    }),
    ("another runtime folder", |a| {
        let entry = a.set_up.as_mut().unwrap();
        entry.runtime_dir = Some("/run/other".into());
    }),
    ("nothing known", |a| a.set_up = None),
];

/// The agent of `kind` is off, and its first agent brings the question, once.
fn is_asked_again(r: &mut Rig, kind: &str, program: &str) -> Asked {
    let mut expected = r.stored(kind).unwrap();
    expected.set_up = None;
    r.start_again(false);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(|e| is_on(e) || is_asked(e)), "{seen:?}");
    assert_eq!(r.ran(), Vec::<String>::new(), "a start runs no command");
    r.agent(1, program, 2000);
    let q = asked(r.host.expect("a question", is_asked));
    assert_eq!(q.adapter, kind);
    r.answer(&q, ConsentChoiceCore::NotNow);
    r.agent(2, program, 2000);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked), "{seen:?}");
    assert_eq!(r.stored(kind), Some(expected), "all else is still known");
    q
}

#[test]
fn a_yes_counts_only_while_it_fits_what_would_be_set_up() {
    for (kind, program, _) in KINDS {
        for (what, differs) in DIFFERS {
            let mut r = rig();
            r.turn_on_whole(kind);
            r.restart();
            assert_eq!(r.answers.state(kind), Some(ConsentState::Added));
            r.start_again(false);
            assert!(r.host.barrier().iter().any(is_on), "{what}: it fits");

            r.change_stored(kind, differs);
            r.ran();
            is_asked_again(&mut r, kind, program);

            // A yes sets it up as it is today.
            let q = r.ask(kind);
            r.answer(&q, ConsentChoiceCore::Add);
            r.host.expect("messages on", is_on);
            r.rest();
            r.start_again(false);
            assert!(r.host.barrier().iter().any(is_on), "{what}: it fits again");
        }
    }
}

/// The file is read, and no command runs.
#[test]
fn a_yes_counts_only_with_the_hook_and_the_rules_in_the_settings() {
    /// The settings lose a text, all they have, or the whole file.
    enum Gone {
        Text(&'static str),
        Sense,
        File,
    }
    let gone = [
        Gone::Text("--wait;"),
        Gone::Text("mcp__witty__send_message"),
        Gone::Sense,
        Gone::File,
    ];
    for change in gone {
        let mut r = rig();
        r.turn_on_whole("claude-code");
        let settings = r.settings().unwrap();
        match change {
            Gone::Text(text) => {
                assert!(settings.contains(text));
                fs::write(&r.fakes.settings, settings.replace(text, "echo")).unwrap();
            }
            Gone::Sense => fs::write(&r.fakes.settings, "{ not json").unwrap(),
            Gone::File => fs::remove_file(&r.fakes.settings).unwrap(),
        }
        r.ran();
        r.start_again(false);
        let seen = r.host.barrier();
        assert!(!seen.iter().any(is_on), "{seen:?}");
        assert_eq!(r.ran(), Vec::<String>::new());
        assert_eq!(r.answers.state("claude-code"), Some(ConsentState::Added));

        // Messages were off since, so nothing but the user turns them on again.
        fs::write(&r.fakes.settings, settings).unwrap();
        r.start_again(false);
        assert!(!r.host.barrier().iter().any(is_on));
    }
}

/// The answer to the new question can be no: what the old yes set up goes too.
#[test]
fn never_after_a_yes_that_no_longer_fits_removes_what_it_set_up() {
    for (kind, program, _) in KINDS {
        let mut r = rig();
        r.turn_on_whole(kind);
        r.change_stored(kind, |a| {
            let command = ["/old/witty-server", "mcp", kind].map(str::to_owned);
            a.set_up = Some(ServerEntry {
                command: command.to_vec(),
                runtime_dir: None,
            });
        });
        r.ran();
        is_asked_again(&mut r, kind, program);
        let q = r.ask(kind);
        r.answer(&q, ConsentChoiceCore::Never);
        r.until("the removal", |r| r.entry(program).is_none());
        r.until("all is gone", |r| !r.stored(kind).unwrap().changing);
        assert_eq!(r.answers.state(kind), Some(ConsentState::Never));
        assert!(!r.settings().unwrap_or_default().contains("witty"));

        r.start_again(false);
        r.agent(1, program, 2000);
        r.agent(2, program, 2000);
        let seen = r.host.barrier();
        assert!(!seen.iter().any(|e| is_on(e) || is_asked(e)), "{seen:?}");
    }
}

/// The setup for it did not come to its end, and yet nothing of it is left: the old answer is back, and counts as little.
#[test]
fn a_yes_that_no_longer_fits_counts_as_little_after_a_failure() {
    for (kind, program, [_, check, _]) in KINDS {
        let mut r = rig();
        r.turn_on_whole(kind);
        r.change_stored(kind, |a| a.set_up = None);
        r.ran();
        is_asked_again(&mut r, kind, program);
        r.breaks(check, "it cannot");
        r.turn_on_in_vain(kind);
        r.rest();
        assert_eq!(r.answers.state(kind), Some(ConsentState::Added));
        assert!(!r.host.barrier().iter().any(is_on));
        r.ask(kind);
    }
}

/// The store could be read only once another answer was to be saved.
#[test]
fn a_yes_that_is_read_late_does_not_count_at_the_next_start_either() {
    let mut r = rig();
    r.turn_on_whole("codex");
    r.answers.fail_to_load(1);
    r.start_again(false);
    let q = r.ask("claude-code");
    r.answer(&q, ConsentChoiceCore::Never);
    r.until("both answers", |r| r.answers.items().len() == 2);
    assert_eq!(r.answers.state("codex"), Some(ConsentState::Added));
    assert!(!r.host.barrier().iter().any(is_on));
    r.ask("codex");
    r.start_again(false);
    assert!(!r.host.barrier().iter().any(is_on));
}
