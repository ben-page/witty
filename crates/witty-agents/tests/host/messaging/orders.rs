//! An answer and a removal at the same time: a server before this one left something, and the first agent of the kind
//! is another chance to remove it, just as the user is asked. All the orders are in the crate's own tests.

use crossbeam_channel::{Receiver, Sender};
use witty_core::{AgentEvent, ConsentChoiceCore, ConsentState, MessagingChange};

use super::rig::*;
use super::vendors::*;

type Held = (Receiver<String>, Sender<()>);

/// Something of an earlier change is left, the user is asked, and an agent opens. No command does its work before
/// [`let_go`].
fn asked_beside_a_removal(kind: &str, program: &str, check: &str) -> (Rig, Asked, Held) {
    let mut r = rig();
    r.turn_on_whole(kind);
    r.breaks(check, "no such program");
    r.turn_off_in_part(kind);
    r.ran();
    r.start_again(false);
    r.until("another try", |r| !r.vendors().ran.is_empty());
    r.rest();
    r.vendors().broken.clear();
    let q = r.ask(kind);
    r.ran();
    let held = r.hold();
    r.agent(1, program, 2000);
    r.host.barrier();
    (r, q, held)
}

fn let_go(r: &Rig, held: Held) {
    *r.fakes.gate.lock().unwrap() = None;
    drop(held);
}

/// What the page says of `kind` until messages are on, or rest: (on, what is done), each once.
fn page(seen: &[AgentEvent]) -> Vec<(bool, Option<MessagingChange>)> {
    let told = seen.iter().filter_map(|e| match e {
        AgentEvent::Messaging { on, change, .. } => Some((*on, *change)),
        _ => None,
    });
    let mut told: Vec<_> = told.collect();
    told.dedup();
    told
}

/// The commands take seconds.
#[test]
fn the_page_hears_that_messages_are_being_turned_on_or_off() {
    use MessagingChange::{TurningOff, TurningOn};
    for (kind, _, [_, check, _]) in KINDS {
        let mut r = rig();
        let q = r.ask(kind);
        r.host.barrier();
        let held = r.hold();
        r.answer(&q, ConsentChoiceCore::Add);
        assert_eq!(
            page(&r.host.barrier()),
            [(false, Some(TurningOn))],
            "{kind}"
        );
        let_go(&r, held);
        let seen = r.host.collect_until("messages on", is_on);
        assert_eq!(page(&seen), [(true, None)], "{kind}");
        r.rest();
        r.host.barrier();

        let held = r.hold();
        r.turn_off(kind);
        let seen = r.host.barrier();
        assert_eq!(page(&seen).last(), Some(&(false, Some(TurningOff))));
        let_go(&r, held);
        r.rest();
        assert_eq!(page(&r.host.barrier()), [(false, None)], "{kind}");

        // It says no more of it once that failed.
        r.breaks(check, "it cannot");
        let q = r.ask(kind);
        r.host.barrier();
        r.answer(&q, ConsentChoiceCore::Add);
        let is_notice = crate::support::is_notice;
        let mut seen = r.host.collect_until("a notice", is_notice);
        r.rest();
        seen.extend(r.host.barrier());
        assert_eq!(page(&seen).first(), Some(&(false, Some(TurningOn))));
        assert_eq!(page(&seen).last(), Some(&(false, None)));
    }
}

#[test]
fn a_yes_beside_a_removal_turns_messages_on() {
    for (kind, program, [_, check, _]) in KINDS {
        let (mut r, q, held) = asked_beside_a_removal(kind, program, check);
        r.answer(&q, ConsentChoiceCore::Add);
        r.host.barrier();
        let_go(&r, held);
        let seen = r.host.collect_until("messages on", is_on);
        assert!(!seen.iter().any(crate::support::is_notice), "{seen:?}");
        r.rest();
        // The entry was there, and no removal ran beside that.
        let own = r.ran().into_iter().filter(|c| c != CODEX_RELOAD);
        assert_eq!(own.collect::<Vec<_>>(), [check]);
        assert!(r.entry(program).is_some());
        let stored = r.stored(kind).unwrap();
        assert!(stored.is_on(), "{stored:?}");
        if kind == "claude-code" {
            assert!(r.settings().unwrap().contains("--wait;"));
        }
        r.start_again(false);
        assert!(r.host.barrier().iter().any(is_on));
    }
}

#[test]
fn a_no_beside_a_removal_is_the_answer() {
    for (kind, program, [_, check, remove]) in KINDS {
        let (mut r, q, held) = asked_beside_a_removal(kind, program, check);
        r.answer(&q, ConsentChoiceCore::Never);
        r.host.barrier();
        let_go(&r, held);
        r.rest();
        assert_eq!(r.ran(), [check, remove]);
        let seen = r.host.barrier();
        assert_eq!(notices(&seen), Vec::<&str>::new());
        assert_eq!(r.entry(program), None);
        let stored = r.stored(kind).unwrap();
        let expected = (Some(ConsentState::Never), false);
        assert_eq!((stored.state, stored.changing), expected);
        r.agent(2, program, 2000);
        assert!(!r.host.barrier().iter().any(is_asked));
    }
}

/// The yes took the removal's place, and nothing came of it.
#[test]
fn a_yes_that_fails_leaves_the_removal_to_go_on() {
    for (kind, program, [add, check, _]) in KINDS {
        let (mut r, q, held) = asked_beside_a_removal(kind, program, check);
        r.vendors().entries.remove(program);
        r.breaks(add, "it cannot");
        r.answer(&q, ConsentChoiceCore::Add);
        let_go(&r, held);
        r.until("the removal", |r| !r.stored(kind).unwrap().changing);
        r.rest();
        let seen = r.host.barrier();
        let told = notices(&seen);
        assert!(told[0].starts_with("Could not turn on"), "{told:?}");
        assert!(told[1].starts_with("Witty removed"), "{told:?}");
        assert_eq!(told.len(), 2);
    }
}

/// No answer: the removal goes on, and the user is told.
#[test]
fn a_removal_waits_for_the_end_of_the_question() {
    for (kind, program, [_, check, _]) in KINDS {
        let (r, q, held) = asked_beside_a_removal(kind, program, check);
        r.answer(&q, ConsentChoiceCore::NotNow);
        let_go(&r, held);
        r.host.expect("a notice", crate::support::is_notice);
        assert_eq!(r.entry(program), None);
    }
}

/// The user finds the dialog again and says no to what they said yes to.
#[test]
fn never_while_messages_are_turned_on_turns_them_off() {
    for (kind, program, _) in KINDS {
        let mut r = rig();
        let q = r.ask(kind);
        let held = r.hold();
        r.answer(&q, ConsentChoiceCore::Add);
        held.0.recv_timeout(crate::support::WAIT).unwrap();
        r.answer(&q, ConsentChoiceCore::Never);
        r.host.barrier();
        assert_eq!(r.answers.state(kind), Some(ConsentState::Never));
        let_go(&r, held);
        r.rest();
        r.until("all is gone", |r| !r.stored(kind).unwrap().changing);
        assert_eq!(r.entry(program), None);
        assert!(!r.host.barrier().iter().any(is_on));
    }
}

/// Two agents are open while what an earlier server left is removed.
#[test]
fn an_offer_is_made_once_the_removal_ends() {
    for (kind, program, _) in KINDS {
        let mut r = rig();
        r.turn_on_whole(kind);
        r.change_stored(kind, |a| {
            a.changing = true;
            a.state = None;
        });
        let held = r.hold();
        r.start_again(false);
        held.0.recv_timeout(crate::support::WAIT).unwrap();
        r.agent(1, program, 2000);
        r.agent(2, program, 2000);
        assert!(!r.host.barrier().iter().any(is_asked));
        let_go(&r, held);
        let q = asked(r.host.expect("a question", is_asked));
        assert_eq!(q.adapter, kind);
    }
}
