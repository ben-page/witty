//! An upgrade's two servers: the older one leaves the answers, and the new one takes them.

use witty_agents::{AgentService, LastSave};
use witty_core::messaging::AgentProcess;
use witty_core::{AgentEvent, ConsentChoiceCore, ConsentState, MessagingAnswers};

use super::rig::*;
use super::vendors::*;
use crate::support::*;

const OLD: AgentProcess = AgentProcess {
    pid: 41,
    start_ticks: 7,
};

/// Which kinds the host said can exchange messages, and which may.
fn said(seen: &[AgentEvent]) -> Vec<(String, bool)> {
    let told = seen.iter().filter_map(|e| match e {
        AgentEvent::Messaging { adapter, on, .. } => Some((adapter.to_string(), *on)),
        _ => None,
    });
    told.collect()
}

fn both(claude: bool, codex: bool) -> Vec<(String, bool)> {
    vec![("claude-code".into(), claude), ("codex".into(), codex)]
}

/// An upgrade ends this process, and a command of the setup with it.
#[test]
fn an_upgrade_does_not_begin_while_an_agent_is_set_up() {
    for (kind, program, [_, check, _]) in KINDS {
        let mut r = rig();
        let q = r.ask(kind);
        let held = r.hold();
        r.answer(&q, ConsentChoiceCore::Add);
        held.0.recv_timeout(WAIT).unwrap();
        assert!(!r.host.service.hold_setups(), "{kind}");
        *r.fakes.gate.lock().unwrap() = None;
        drop(held);
        r.host.expect("messages on", is_on);
        r.until("the end of it", |r| r.host.service.hold_setups());

        // Nothing starts from now on. "Off" counts all the same.
        r.ran();
        r.turn_off(kind);
        let seen = r.host.barrier();
        assert_eq!(said(&seen), [(kind.to_owned(), false)]);
        let stored = r.stored(kind).unwrap();
        assert_eq!(
            (stored.state, stored.changing),
            (Some(ConsentState::Never), true)
        );
        assert_eq!(r.ran(), Vec::<String>::new());
        let told = r.turn_on_in_vain(kind);
        assert!(told.contains("a newer Witty is taking over"), "{told}");
        assert_eq!(r.ran(), Vec::<String>::new());

        // It did not happen: what waited is done.
        r.host.service.go_on_with_setups();
        r.until("the removal", |r| r.entry(program).is_none());
        r.until("all is gone", |r| !r.stored(kind).unwrap().changing);
        assert_eq!(r.ran()[0], check);
        let seen = r.host.barrier();
        assert_eq!(notices(&seen), Vec::<&str>::new());
        r.turn_on_whole(kind);
    }
}

/// A host whose next save again would come in an hour: only an extra one can be in time.
#[test]
fn the_last_save_has_what_could_not_be_saved_before() {
    let mut r = rig_slow_to_save();
    r.turn_on_whole("codex");
    r.until("the end of it", |r| r.host.service.hold_setups());
    r.answers.fail(1);
    r.turn_off("codex");
    r.host.expect("a notice", is_notice);
    assert_eq!(r.answers.state("codex"), Some(ConsentState::Added));

    let saved = r.host.service.leave_answers(Some(OLD)).unwrap();
    assert_eq!(saved.recv_timeout(WAIT), Ok(true));
    let kept = r.answers.kept();
    assert_eq!(kept.handed_over_by, Some(OLD));
    let left = r.stored("codex").unwrap();
    assert_eq!(
        (left.state, left.changing),
        (Some(ConsentState::Never), true)
    );

    // The store is the new server's now.
    r.answers.put(MessagingAnswers::default());
    r.turn_off("codex");
    r.host.barrier();
    r.start_again(true);
    assert_eq!(r.answers.kept(), MessagingAnswers::default());
}

#[test]
fn a_last_save_that_fails_is_told_and_not_tried_again() {
    let mut r = rig_slow_to_save();
    r.turn_on_whole("codex");
    let on = r.answers.kept();
    r.until("the end of it", |r| r.host.service.hold_setups());
    r.answers.fail(2);
    r.turn_off("codex");
    r.host.expect("a notice", is_notice);
    let saved = r.host.service.leave_answers(Some(OLD)).unwrap();
    assert_eq!(saved.recv_timeout(WAIT), Ok(false));
    r.start_again(true);
    assert_eq!(r.answers.kept(), on, "it names no process");
}

/// Until the older server let go, its answers can still change.
#[test]
fn the_new_host_reads_the_answers_once_it_may() {
    let mut r = rig();
    r.turn_on_whole("claude-code");
    r.turn_on_whole("codex");
    r.restart();
    r.start_again(true);
    r.agent(1, "claude", 2000);
    r.agent(2, "codex", 2000);
    let seen = r.host.barrier();
    assert_eq!(said(&seen), []);
    assert!(
        !seen.iter().any(|e| is_asked(e) || is_notice(e)),
        "{seen:?}"
    );

    let mut kept = r.answers.kept();
    kept.items.retain(|a| a.adapter.as_str() != "codex");
    kept.items.push(answer("codex", ConsentState::Never));
    kept.handed_over_by = Some(OLD);
    r.answers.put(kept);
    r.host.service.take_answers(LastSave::By(Some(OLD)), WAIT);
    // Told before it returns.
    let seen: Vec<_> = r.host.rx.try_iter().collect();
    assert_eq!(said(&seen), both(true, false));
    assert!(!r.host.barrier().iter().any(is_asked));
}

/// A plain start after all: whatever is stored is the last.
#[test]
fn a_host_without_an_older_server_takes_what_is_stored() {
    let mut r = rig();
    r.turn_on_whole("codex");
    r.restart();
    r.start_again(true);
    r.host.service.take_answers(LastSave::Any, WAIT);
    let seen: Vec<_> = r.host.rx.try_iter().collect();
    assert_eq!(said(&seen), both(false, true));
}

/// Its last save can be missing a "no", so a "yes" is asked for again.
#[test]
fn without_the_older_servers_last_save_no_yes_counts() {
    let other = AgentProcess {
        start_ticks: 8,
        ..OLD
    };
    for (by, old) in [
        (None, Some(OLD)),
        (Some(other), Some(OLD)),
        (Some(OLD), None),
        (None, None),
    ] {
        let mut r = rig();
        r.turn_on_whole("codex");
        r.restart();
        let mut kept = r.answers.kept();
        kept.items.push(answer("claude-code", ConsentState::Never));
        kept.handed_over_by = by;
        r.answers.put(kept);
        r.start_again(true);
        r.host.service.take_answers(LastSave::By(old), WAIT);
        let seen: Vec<_> = r.host.rx.try_iter().collect();
        assert_eq!(said(&seen), both(false, false), "{by:?} {old:?}");
        r.agent(1, "claude", 2000);
        r.agent(2, "codex", 2000);
        let q = asked(r.host.expect("a question", is_asked));
        assert_eq!(q.adapter, "codex");
    }
}

/// The older server did not come to the end of a change: that is finished here.
#[test]
fn the_new_host_finishes_what_the_older_one_left() {
    let mut r = rig();
    r.turn_on_whole("codex");
    r.until("the end of it", |r| r.host.service.hold_setups());
    r.turn_off("codex");
    let saved = r.host.service.leave_answers(Some(OLD)).unwrap();
    assert_eq!(saved.recv_timeout(WAIT), Ok(true));
    r.start_again(true);
    r.host.service.take_answers(LastSave::By(Some(OLD)), WAIT);
    r.host.expect("a notice", is_notice);
    assert_eq!(r.entry("codex"), None);
    let left = r.stored("codex").unwrap();
    assert_eq!(
        (left.state, left.changing),
        (Some(ConsentState::Never), false)
    );
}
