//! An upgrade's two servers: the older one leaves the answers, and the new one takes them.

use witty_agents::{AgentCmd, AgentService, LastSave};
use witty_core::messaging::AgentProcess;
use witty_core::{
    AgentEvent, AskedAgain, ConsentChoiceCore, ConsentState, ForegroundProcess, MessagingAnswers,
};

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
        r.click(kind);
        let seen = r.host.barrier();
        assert!(!seen.iter().any(is_asked), "{seen:?}");
        assert_eq!(r.ran(), Vec::<String>::new());

        // It did not happen: what waited is done, and then the user is asked.
        r.host.service.go_on_with_setups();
        let seen = r.host.collect_until("a question", is_asked);
        assert_eq!(notices(&seen), Vec::<&str>::new());
        assert_eq!(r.entry(program), None);
        assert!(!r.stored(kind).unwrap().changing);
        assert_eq!(r.ran()[0], check);
        let q = asked(seen.into_iter().next_back().unwrap());
        r.answer(&q, ConsentChoiceCore::Add);
        r.host.expect("messages on", is_on);
    }
}

/// The next upgrade can begin before the host has gone on after one that did not happen.
#[test]
fn an_upgrade_right_after_another_holds_the_setups_too() {
    for (kind, ..) in KINDS {
        let mut r = rig();
        r.turn_on_whole(kind);
        r.ran();
        assert!(r.host.service.hold_setups());
        r.host.service.go_on_with_setups();
        assert!(r.host.service.hold_setups());
        r.turn_off(kind);
        r.host.barrier();
        assert!(r.stored(kind).unwrap().changing, "{kind}");
        assert_eq!(r.ran(), Vec::<String>::new());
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
        assert_eq!(q.again, Some(AskedAgain::MaybeOff));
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

/// The user turned messages off for the agent of `kind`, the older server could not save that, and the new one took over.
fn off_was_not_saved(kind: &str) -> Rig {
    let mut r = rig_slow_to_save();
    r.turn_on_whole(kind);
    r.until("the end of it", |r| r.host.service.hold_setups());
    r.answers.fail(2);
    r.turn_off(kind);
    r.host.expect("a notice", is_notice);
    let saved = r.host.service.leave_answers(Some(OLD)).unwrap();
    assert_eq!(saved.recv_timeout(WAIT), Ok(false));
    r.start_again(true);
    r
}

fn takes_over(r: &mut Rig) {
    r.host.service.take_answers(LastSave::By(Some(OLD)), WAIT);
    assert!(!r.host.barrier().iter().any(is_on));
}

/// The user does not answer the new question, or not now.
#[test]
fn a_yes_that_did_not_count_after_an_upgrade_does_not_count_after_a_restart() {
    for (kind, program, _) in KINDS {
        for answers in [false, true] {
            let mut r = off_was_not_saved(kind);
            takes_over(&mut r);
            r.agent(1, program, 2000);
            let q = asked(r.host.expect("a question", is_asked));
            if answers {
                r.answer(&q, ConsentChoiceCore::NotNow);
                r.host.barrier();
            }
            r.start_again(false);
            assert!(!r.host.barrier().iter().any(is_on), "{kind}");
            // It is asked about again, and what it set up is still known.
            r.agent(2, program, 2000);
            let q = asked(r.host.expect("a question", is_asked));
            assert_eq!(q.again, Some(AskedAgain::Earlier));
            r.turn_off(kind);
            r.until("the removal", |r| r.entry(program).is_none());
            r.until("all is gone", |r| !r.stored(kind).unwrap().changing);
            assert!(!r.settings().unwrap_or_default().contains("witty"));
        }
    }
}

#[test]
fn a_yes_that_did_not_count_after_an_upgrade_does_not_count_after_the_next() {
    for (kind, ..) in KINDS {
        let mut r = off_was_not_saved(kind);
        takes_over(&mut r);
        let saved = r.host.service.leave_answers(Some(OLD)).unwrap();
        assert_eq!(saved.recv_timeout(WAIT), Ok(true));
        r.start_again(true);
        takes_over(&mut r);
    }
}

/// The disk is no better for the new server: it goes on trying.
#[test]
fn that_a_yes_does_not_count_is_saved_once_that_works() {
    let unwell: [fn(&MemAnswers); 2] = [|a| a.fail(2), |a| a.fail_to_load(3)];
    for unwell in unwell {
        let mut r = rig();
        r.turn_on_whole("codex");
        r.restart();
        r.start_again(true);
        unwell(&r.answers);
        takes_over(&mut r);
        r.until("it is saved", |r| {
            r.stored("codex").unwrap().set_up.is_none()
        });
        r.start_again(false);
        assert!(!r.host.barrier().iter().any(is_on));
    }
}

#[test]
fn a_new_yes_counts_after_a_restart() {
    for (kind, ..) in KINDS {
        let mut r = off_was_not_saved(kind);
        takes_over(&mut r);
        r.turn_on_whole(kind);
        r.start_again(false);
        assert!(r.host.barrier().iter().any(is_on), "{kind}");
    }
}

/// The user says yes just before an upgrade begins.
#[test]
fn a_yes_during_an_upgrade_waits_for_its_end() {
    for (kind, program, _) in KINDS {
        for happens in [false, true] {
            let mut r = rig();
            let q = r.ask(kind);
            assert!(r.host.service.hold_setups());
            r.answer(&q, ConsentChoiceCore::Add);
            let seen = r.host.barrier();
            assert_eq!(notices(&seen), Vec::<&str>::new());
            assert_eq!(r.ran(), Vec::<String>::new());
            if happens {
                let saved = r.host.service.leave_answers(Some(OLD)).unwrap();
                assert_eq!(saved.recv_timeout(WAIT), Ok(true));
                // Its windows are on their way to the new server.
                assert_eq!(notices(&r.host.barrier()), Vec::<&str>::new());
                r.start_again(true);
                r.host.service.take_answers(LastSave::By(Some(OLD)), WAIT);
                let seen = r.host.barrier();
                let told = notices(&seen);
                assert_eq!(told.len(), 1, "{told:?}");
                assert!(told[0].contains("were not turned on"), "{told:?}");
                assert!(told[0].contains("Witty was upgraded"), "{told:?}");
                assert!(!seen.iter().any(is_on));
                assert_eq!(r.entry(program), None);
                // Neither a yes nor said again.
                assert_eq!(r.stored(kind), None);
                r.start_again(false);
                let seen = r.host.barrier();
                assert_eq!(notices(&seen), Vec::<&str>::new());
                assert!(!seen.iter().any(is_on));
            } else {
                r.host.service.go_on_with_setups();
                r.host.expect("messages on", is_on);
                assert!(r.entry(program).is_some());
            }
        }
    }
}

/// One kind is done, the other is not.
#[test]
fn an_upgrade_waits_for_the_setups_of_every_kind() {
    let mut r = rig();
    let q = r.ask("claude-code");
    let (written, go) = r.hold_write();
    r.answer(&q, ConsentChoiceCore::Add);
    written.recv_timeout(WAIT).unwrap();
    r.turn_on("codex");
    r.turn_off("codex");
    r.host.barrier();
    r.until("all is gone", |r| {
        r.stored("codex").is_some_and(|a| !a.changing)
    });
    // Its end is stored just before it is over.
    r.host.barrier();
    assert!(!r.host.service.hold_setups());
    go.send(()).unwrap();
    r.host.expect("messages on", is_on);
    r.rest();
}

/// The store could be read only as the older server left it: what it holds stands.
#[test]
fn a_yes_that_an_upgrade_cut_short_leaves_the_stored_answer() {
    for (kind, ..) in KINDS {
        let mut r = rig_with(&[(kind, ConsentState::Never)], no_hooks());
        r.answers.fail_to_load(1);
        r.start_again(false);
        let q = r.ask(kind);
        assert!(r.host.service.hold_setups());
        r.answer(&q, ConsentChoiceCore::Add);
        let saved = r.host.service.leave_answers(Some(OLD)).unwrap();
        assert_eq!(saved.recv_timeout(WAIT), Ok(true));
        r.start_again(true);
        r.host.service.take_answers(LastSave::By(Some(OLD)), WAIT);
        assert_eq!(notices(&r.host.barrier()).len(), 1);
        assert_eq!(r.answers.state(kind), Some(ConsentState::Never));
        r.start_again(false);
        assert_eq!(notices(&r.host.barrier()), Vec::<&str>::new());
    }
}

/// Right after an upgrade the host knows an agent by its terminal's profile before it knows what runs there. Only that
/// has the program's path, or the `PATH` that it is on where it runs in `node`.
#[test]
fn the_program_in_the_terminal_is_named_right_after_an_upgrade() {
    for in_node in [false, true] {
        let mut r = rig();
        let program = r.dir.path().join("codex").display().to_string();
        std::fs::write(&program, "").unwrap();
        r.procs.put(ForegroundProcess {
            exe: (!in_node).then(|| program.clone()),
            env: vec![("PATH".into(), "/agent/bin".into())],
            ..process(9002, "codex")
        });
        r.agent(1, "claude", 10);
        r.host.send(AgentCmd::TerminalStarted {
            terminal: t(2),
            cwd: None,
            profile_adapter: Some(id("codex")),
        });
        let seen = r.host.barrier();
        let first = asked(seen.into_iter().find(is_asked).expect("a question"));
        assert_eq!(first.adapter, "claude-code", "{}", first.command);
        r.answer(&first, ConsentChoiceCore::NotNow);
        let seen = r.host.barrier();
        assert!(!seen.iter().any(is_asked), "{seen:?}");

        r.host.send(AgentCmd::Foreground {
            terminal: t(2),
            pid: Some(9002),
            shell: false,
        });
        let q = asked(r.host.expect("a question about messages", is_asked));
        assert_eq!(q.adapter, "codex");
        if !in_node {
            let named = q.command.starts_with(&format!("{program} "));
            assert!(named, "{}", q.command);
            continue;
        }
        r.answer(&q, ConsentChoiceCore::Add);
        r.host.expect("messages on", is_on);
        let env = r.vendors().env.clone();
        let path = env.iter().find(|(k, _)| k == "PATH").unwrap();
        assert_eq!(path.1, "/agent/bin");
    }
}
