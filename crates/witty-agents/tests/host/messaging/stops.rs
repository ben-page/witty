//! Changes that are interrupted: by the user, and by the end of the host.

use std::fs;

use crossbeam_channel::{Receiver, Sender};
use witty_core::{ConsentChoiceCore, ConsentState};

use super::rig::*;
use super::vendors::*;
use crate::support::*;

/// The user's settings, with a rule of their own that is also one of Witty's.
const USERS_RULE: &str =
    "{\n  \"permissions\": {\n    \"allow\": [\n      \"mcp__witty__list_agents\"\n    ]\n  }\n}\n";

/// Lets the command that waits go on, and gives the next one.
fn next((told, go): &(Receiver<String>, Sender<()>)) -> String {
    let _ = go.send(());
    told.recv_timeout(WAIT).unwrap()
}

/// The user turns messages off while Witty writes its rules beside theirs.
#[test]
fn off_during_the_settings_write_keeps_the_users_own_rule() {
    let mut r = rig();
    fs::write(&r.fakes.settings, USERS_RULE).unwrap();
    let q = r.ask("claude-code");
    let (written, go) = r.hold_write();
    r.answer(&q, ConsentChoiceCore::Add);
    written.recv_timeout(WAIT).unwrap();
    assert!(r.settings().unwrap().contains("mcp__witty__send_message"));
    r.turn_off("claude-code");
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_on), "{seen:?}");
    go.send(()).unwrap();
    r.until("the removal", |r| r.entry("claude").is_none());
    assert_eq!(r.settings().unwrap(), USERS_RULE);
    assert_eq!(r.answers.state("claude-code"), Some(ConsentState::Never));
}

/// Whatever ends the server before the last step, the store says that something of Witty's can be there.
#[test]
fn a_change_is_stored_before_its_first_command() {
    for (kind, _, [_, check, _]) in KINDS {
        let r = rig();
        let q = r.ask(kind);
        let held = r.hold();
        r.answer(&q, ConsentChoiceCore::Add);
        assert_eq!(held.0.recv_timeout(WAIT).unwrap(), check);
        let stored = r.stored(kind).unwrap();
        assert_eq!((stored.state, stored.changing), (None, true), "{kind}");
        *r.fakes.gate.lock().unwrap() = None;
        drop(held);
        r.host.expect("messages on", is_on);
        let stored = r.stored(kind).unwrap();
        assert_eq!(
            (stored.state, stored.changing),
            (Some(ConsentState::Added), false)
        );
        let command = [EXE, "mcp", kind].map(str::to_owned).to_vec();
        assert_eq!(stored.set_up.unwrap().command, command);
    }
}

#[test]
fn nothing_is_changed_if_that_cannot_be_stored() {
    for (kind, ..) in KINDS {
        let r = rig();
        r.answers.fail(1);
        let told = r.turn_on_in_vain(kind);
        assert!(told.contains("the disk is full"), "{told}");
        assert_eq!(r.ran(), Vec::<String>::new());
        r.until("the store as it was", |r| r.answers.items().is_empty());
    }
}

/// The server is killed after each of its commands in turn. The next one takes away what is there, and says so once.
#[test]
fn a_start_undoes_a_change_that_was_never_finished() {
    for (kind, program, _) in KINDS {
        for commands in 0..3 {
            let mut r = rig();
            fs::write(&r.fakes.settings, USERS_RULE).unwrap();
            let q = r.ask(kind);
            let held = r.hold();
            r.answer(&q, ConsentChoiceCore::Add);
            held.0.recv_timeout(WAIT).unwrap();
            for _ in 0..commands {
                next(&held);
            }
            let (stored, entries) = (r.answers.kept(), r.vendors().entries.clone());
            assert_eq!(entries.contains_key(program), commands == 2);
            *r.fakes.gate.lock().unwrap() = None;
            drop(held);
            r.host.expect("messages on", is_on);
            r.rest();
            if commands < 2 {
                fs::write(&r.fakes.settings, USERS_RULE).unwrap();
            }
            r.vendors().entries = entries;
            r.answers.put(stored);

            r.start_again(false);
            let seen = r.host.collect_until("a notice", is_notice);
            assert!(!seen.iter().any(is_on), "{seen:?}");
            let told = notices(&seen)[0];
            assert!(told.contains("did not finish"), "{told}");
            assert!(told.contains("removed"), "{told}");
            assert_eq!((r.entry(program), r.answers.items()), (None, vec![]));
            assert_eq!(r.settings().unwrap(), USERS_RULE);
            let seen = r.host.barrier();
            assert_eq!(notices(&seen), Vec::<&str>::new());
            r.restart();
            assert_eq!(notices(&r.host.barrier()), Vec::<&str>::new());
        }
    }
}

/// A yes in the middle of a change is none.
#[test]
fn a_yes_that_is_being_changed_does_not_count() {
    for (kind, program, _) in KINDS {
        let mut r = rig();
        r.turn_on_whole(kind);
        r.change_stored(kind, |a| a.changing = true);
        r.start_again(false);
        let seen = r.host.collect_until("a notice", is_notice);
        assert!(!seen.iter().any(is_on), "{seen:?}");
        assert_eq!((r.entry(program), r.answers.items()), (None, vec![]));
    }
}

/// "Off" is stored at once, and as not done until all is gone.
#[test]
fn a_start_goes_on_with_a_removal() {
    for (kind, program, [_, check, _]) in KINDS {
        let mut r = rig();
        r.turn_on_whole(kind);
        let held = r.hold();
        r.turn_off(kind);
        assert_eq!(held.0.recv_timeout(WAIT).unwrap(), check);
        let (stored, entries) = (r.answers.kept(), r.vendors().entries.clone());
        let off = r.stored(kind).unwrap();
        assert_eq!((off.state, off.changing), (Some(ConsentState::Never), true));
        *r.fakes.gate.lock().unwrap() = None;
        drop(held);
        r.until("all is gone", |r| !r.stored(kind).unwrap().changing);
        assert_eq!(r.entry(program), None);

        r.vendors().entries = entries;
        r.answers.put(stored);
        r.start_again(false);
        r.host.expect("a notice", is_notice);
        assert_eq!(r.entry(program), None);
        let off = r.stored(kind).unwrap();
        assert_eq!(
            (off.state, off.changing),
            (Some(ConsentState::Never), false)
        );
        r.agent(1, program, 2000);
        r.agent(2, program, 2000);
        let seen = r.host.barrier();
        assert!(!seen.iter().any(is_asked), "{seen:?}");
    }
}

/// The server's `PATH` may not have the agent's program. An agent's own has, so its next start is another chance.
#[test]
fn what_a_start_cannot_remove_is_said_and_goes_with_the_next_agent() {
    for (kind, program, [_, check, remove]) in KINDS {
        let mut r = rig();
        r.turn_on_whole(kind);
        r.breaks(check, "no such program");
        let told = r.turn_off_in_part(kind);
        assert!(told.contains(&format!("{remove}` removes it")), "{told}");
        assert!(r.stored(kind).unwrap().changing);

        r.start_again(false);
        let seen = r.host.collect_until("a notice", is_notice);
        let told = notices(&seen)[0];
        assert!(told.contains("no such program"), "{told}");
        assert!(told.contains(&format!("{remove}` removes it")), "{told}");
        assert!(r.stored(kind).unwrap().changing);
        let seen = r.host.barrier();
        assert_eq!(notices(&seen), Vec::<&str>::new());

        // One more try that fails says nothing new.
        r.ran();
        r.agent(1, program, 2000);
        r.until("another try", |r| !r.vendors().ran.is_empty());
        let seen = r.host.barrier();
        assert_eq!(notices(&seen), Vec::<&str>::new());
        r.start_again(false);
        r.host.expect("a notice", is_notice);
        r.vendors().broken.clear();
        r.agent(1, program, 2000);
        let seen = r.host.collect_until("a notice", is_notice);
        assert!(notices(&seen)[0].contains("removed"), "{seen:?}");
        assert_eq!(r.entry(program), None);
        assert!(!r.stored(kind).unwrap().changing);
    }
}

/// What failed and is all undone leaves the store as it was, and what may have left something does not.
#[test]
fn a_failure_is_unfinished_only_if_something_may_be_left() {
    for (kind, _, [add, check, _]) in KINDS {
        let r = rig_with(&[(kind, ConsentState::Never)], no_hooks());
        let before = r.answers.items();
        r.breaks(add, "it cannot");
        r.turn_on_in_vain(kind);
        r.until("the store as it was", |r| r.answers.items() == before);

        let r = rig_with(&[(kind, ConsentState::Never)], no_hooks());
        r.breaks_after(check, 1, Ok(bad_usage()));
        r.turn_on_in_vain(kind);
        let stored = r.stored(kind).unwrap();
        assert_eq!(
            (stored.state, stored.changing),
            (Some(ConsentState::Never), true)
        );
    }
}
