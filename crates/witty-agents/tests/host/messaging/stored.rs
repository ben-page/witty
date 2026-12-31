//! A stored yes, and what is there at the next start.

use std::fs;

use witty_agents::AgentCmd;
use witty_core::{
    AskedAgain, AskedIn, ConsentChoiceCore, ConsentState, MessagingAnswer, ServerEntry,
};

use super::rig::*;
use super::vendors::*;
use crate::support::{is_notice, t};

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
    let again = if expected.set_up.is_some() {
        AskedAgain::Changed
    } else {
        AskedAgain::Earlier
    };
    expected.set_up = None;
    r.start_again(false);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(|e| is_on(e) || is_asked(e)), "{seen:?}");
    assert_eq!(r.ran(), Vec::<String>::new(), "a start runs no command");
    r.agent(1, program, 2000);
    let q = asked(r.host.expect("a question", is_asked));
    assert_eq!(q.adapter, kind);
    assert_eq!(q.again, Some(again));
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
        assert_eq!(r.ask(kind).again, Some(AskedAgain::Earlier));
        r.turn_off(kind);
        r.rest();
        assert_eq!(r.ask(kind).again, None, "they said no since");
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
    assert_eq!(r.ask("codex").again, Some(AskedAgain::Earlier));
    r.start_again(false);
    assert!(!r.host.barrier().iter().any(is_on));
}

/// The store has the yes still: it could not be told that it no longer counts either.
#[test]
fn a_never_that_is_not_saved_over_a_yes_says_that_messages_may_be_on_again() {
    let mut r = rig_slow_to_save();
    r.turn_on_whole("codex");
    r.change_stored("codex", |a| {
        a.set_up.as_mut().unwrap().command[0] = "/old/witty-server".into();
        a.changing = false;
    });
    r.answers.fail(2);
    r.start_again(false);
    let q = r.ask("codex");
    r.answer(&q, ConsentChoiceCore::Never);
    let seen = r.host.collect_until("a notice", is_notice);
    let told = notices(&seen)[0];
    assert!(
        told.contains("may be on again after the server restarts"),
        "{told}"
    );

    // With no yes in the store it can only ask again.
    let r = rig_slow_to_save();
    let q = r.ask("codex");
    r.answers.fail(1);
    r.answer(&q, ConsentChoiceCore::Never);
    let seen = r.host.collect_until("a notice", is_notice);
    let told = notices(&seen)[0];
    assert!(
        told.contains("may ask again after the server restarts"),
        "{told}"
    );
}

/// Nothing can be asked about settings that Witty cannot read.
#[test]
fn that_a_yes_no_longer_counts_is_said_once_if_it_cannot_be_asked() {
    let mut r = rig();
    r.turn_on_whole("claude-code");
    let settings = r.settings().unwrap();
    fs::write(&r.fakes.settings, "{ not json").unwrap();
    r.start_again(false);
    r.agent(1, "claude", 2000);
    let seen = r.host.collect_until("a notice", is_notice);
    let told = notices(&seen)[0];
    assert!(
        told.starts_with("Messages are off for Claude Code"),
        "{told}"
    );
    assert!(told.contains("settings.json"), "{told}");
    r.agent(2, "claude", 2000);
    r.start_again(false);
    r.agent(1, "claude", 2000);
    let seen = r.host.barrier();
    assert_eq!(notices(&seen), Vec::<&str>::new());

    fs::write(&r.fakes.settings, settings).unwrap();
    r.agent(2, "claude", 2000);
    r.host.expect("a question", is_asked);
}

/// The server starts before a window is there, so its first question reached nobody.
#[test]
fn what_no_window_could_show_is_asked_in_the_first_that_can() {
    for (kind, program, _) in KINDS {
        let mut r = rig();
        r.turn_on_whole(kind);
        r.change_stored(kind, |a| a.set_up = None);
        r.start_again(false);
        r.agent(1, program, 2000);
        let q = asked(r.host.expect("a question", is_asked));
        r.host.send(AgentCmd::MessagesConsentDropped {
            adapter: id(&q.adapter),
            question: q.number,
        });
        let shown = |r: &Rig, n| r.host.send(AgentCmd::OfferMessages { shown: vec![t(n)] });
        // A window without the agent is not the one.
        shown(&r, 5);
        assert!(!r.host.barrier().iter().any(is_asked));
        shown(&r, 1);
        shown(&r, 1);
        let seen = r.host.barrier();
        assert_eq!(seen.iter().filter(|e| is_asked(e)).count(), 1, "{seen:?}");
        let q = asked(seen.into_iter().find(is_asked).unwrap());
        r.answer(&q, ConsentChoiceCore::NotNow);
        shown(&r, 1);
        assert!(!r.host.barrier().iter().any(is_asked));
    }
}

/// They said "Not now" to the offer. That they looked at the question once more does not bring it back.
#[test]
fn a_question_the_user_asked_for_is_no_offer_that_was_missed() {
    let mut r = rig();
    r.agent(1, "codex", 2000);
    r.agent(2, "codex", 2000);
    let q = asked(r.host.expect("an offer", is_asked));
    r.answer(&q, ConsentChoiceCore::NotNow);
    let q = r.ask("codex");
    r.host.send(AgentCmd::MessagesConsentDropped {
        adapter: id(&q.adapter),
        question: q.number,
    });
    r.agent(3, "codex", 2000);
    r.host.send(AgentCmd::OfferMessages { shown: vec![t(1)] });
    assert!(!r.host.barrier().iter().any(is_asked));
}

/// A window shows an agent while the user is asked about something else. What is asked next goes to the newest agent,
/// which no window may show: the server says so, and which ones are shown.
#[test]
fn an_offer_that_came_in_between_reaches_a_window() {
    let mut r = rig();
    r.agent(1, "codex", 2000);
    r.agent(2, "claude", 2000);
    let q = asked(r.host.expect("an offer", is_asked));
    assert_eq!(q.adapter, "claude-code");
    r.agent(3, "codex", 2000);
    let shown = || AgentCmd::OfferMessages { shown: vec![t(1)] };
    r.host.send(shown());
    assert!(!r.host.barrier().iter().any(is_asked));
    r.answer(&q, ConsentChoiceCore::NotNow);
    let q = asked(r.host.expect("the next offer", is_asked));
    assert_eq!(q.ask, AskedIn::Terminal(t(3)));
    r.host.send(AgentCmd::MessagesConsentDropped {
        adapter: id(&q.adapter),
        question: q.number,
    });
    r.host.send(shown());
    let q = asked(r.host.expect("it again", is_asked));
    assert_eq!(q.ask, AskedIn::Terminal(t(1)));
}
