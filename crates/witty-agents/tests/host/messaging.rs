//! Turning messages between agents on and off: the question, the agent's own commands, its settings file, and what the
//! host remembers.

mod check;
mod orders;
mod rig;
mod slow_settings;
mod stops;
mod stored;
mod upgrades;
mod vendors;

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use witty_agents::{AgentCmd, CodexAdapter, HostMessaging};
use witty_core::{
    AgentEvent, AskedIn, ConsentChoiceCore, ConsentState, ForegroundProcess, TerminalId,
};

use self::rig::*;
use self::vendors::*;
use crate::support::*;
use crate::wake::start_messaging;

#[test]
fn add_runs_the_command_checks_it_then_writes_the_settings() {
    let r = rig();
    let q = r.ask("claude-code");
    assert_eq!(q.ask, AskedIn::Window(window()));
    assert_eq!(q.again, None);
    let folder = r.dir.path().to_str().unwrap();
    assert_eq!(
        q.command,
        format!("CLAUDE_CONFIG_DIR={folder} {CLAUDE_ADD}")
    );
    let settings = q.settings.as_ref().unwrap();
    assert_eq!(settings.path, format!("{folder}/settings.json"));
    assert!(!q.file_exists);
    assert_eq!(r.ran(), Vec::<String>::new(), "a question changes nothing");
    assert_eq!(r.settings(), None);

    r.answer(&q, ConsentChoiceCore::Add);
    let seen = r.host.collect_until("messages on", is_on);
    assert_eq!(notices(&seen), Vec::<&str>::new());
    let ran: Vec<(String, bool)> = r.vendors().ran.clone();
    let steps = [CLAUDE_CHECK, CLAUDE_ADD, CLAUDE_CHECK];
    assert_eq!(ran, steps.map(|s| (s.to_owned(), false)), "then the file");
    let written: serde_json::Value = serde_json::from_str(&r.settings().unwrap()).unwrap();
    let shown: serde_json::Value = serde_json::from_str(&settings.addition).unwrap();
    assert_eq!(written, shown);
    assert_eq!(r.answers.state("claude-code"), Some(ConsentState::Added));
    r.turn_off("claude-code");
    r.rest();
    assert!(r.ask("claude-code").file_exists);
}

/// The commands change the configuration that the shown file belongs to: the server's.
#[test]
fn the_commands_get_the_servers_environment_and_the_agents_path() {
    let r = rig();
    let mut p = process(9001, "codex");
    p.env = vec![
        ("PATH".into(), "/agent/bin".into()),
        ("CODEX_HOME".into(), "/elsewhere".into()),
    ];
    r.agent_is(1, p);
    let q = r.ask("codex");
    assert_eq!(q.command, CODEX_ADD);
    assert_eq!(q.settings, None);
    r.answer(&q, ConsentChoiceCore::Add);
    r.host.expect("messages on", is_on);
    let mut env = r.vendors().env.clone();
    env.sort();
    let folder = r.dir.path().to_str().unwrap();
    let expected = [("CLAUDE_CONFIG_DIR", folder), ("PATH", "/agent/bin")];
    assert_eq!(env, expected.map(|(k, v)| (k.to_owned(), v.to_owned())));
}

#[test]
fn a_failed_settings_write_removes_the_entry_and_says_so() {
    let r = rig();
    let q = r.ask("claude-code");
    // While the commands run, someone leaves the file half written.
    let (told, go) = r.hold();
    r.answer(&q, ConsentChoiceCore::Add);
    assert_eq!(told.recv_timeout(WAIT).unwrap(), CLAUDE_CHECK);
    fs::write(&r.fakes.settings, "{\"model\":").unwrap();
    for _ in 0..5 {
        go.send(()).unwrap();
    }
    let ev = r.host.expect("a notice", is_notice);
    let told = format!("{ev:?}");
    assert!(
        told.contains("Could not turn on messages for Claude Code"),
        "{told}"
    );
    assert_eq!(r.entry("claude"), None);
    let steps = [
        CLAUDE_CHECK,
        CLAUDE_ADD,
        CLAUDE_CHECK,
        CLAUDE_CHECK,
        CLAUDE_REMOVE,
    ];
    assert_eq!(r.ran(), steps);
    assert_eq!(r.settings().unwrap(), "{\"model\":");
    assert_eq!(r.answers.items(), []);
}

/// `claude mcp add` can move an old setting of its own into `settings.json`, and so can any other start of `claude`.
#[test]
fn what_the_agents_own_commands_change_in_the_settings_is_kept() {
    for during in [CLAUDE_CHECK, CLAUDE_ADD] {
        for before in [None, Some("{\"theme\":\"dark\"}")] {
            let r = rig();
            if let Some(text) = before {
                fs::write(&r.fakes.settings, text).unwrap();
            }
            let q = r.ask("claude-code");
            let (told, go) = r.hold();
            r.answer(&q, ConsentChoiceCore::Add);
            while told.recv_timeout(WAIT).unwrap() != during {
                go.send(()).unwrap();
            }
            fs::write(&r.fakes.settings, "{\"model\":\"opus\"}").unwrap();
            for _ in 0..5 {
                go.send(()).unwrap();
            }
            let seen = r.host.collect_until("messages on", is_on);
            assert_eq!(notices(&seen), Vec::<&str>::new());
            let mut written: serde_json::Value =
                serde_json::from_str(&r.settings().unwrap()).unwrap();
            let moved = written.as_object_mut().unwrap().shift_remove("model");
            assert_eq!(moved, Some("opus".into()));
            let shown: serde_json::Value =
                serde_json::from_str(&q.settings.unwrap().addition).unwrap();
            assert_eq!(written, shown, "Witty adds what it showed, and no more");
        }
    }
}

/// A late Add allows only what was shown.
#[test]
fn a_file_that_changed_since_the_question_stops_it_before_any_command() {
    let r = rig();
    let q = r.ask("claude-code");
    fs::write(&r.fakes.settings, "{}").unwrap();
    r.answer(&q, ConsentChoiceCore::Add);
    r.host.expect("a notice", is_notice);
    assert_eq!(r.ran(), Vec::<String>::new());
    assert_eq!(r.settings().unwrap(), "{}");
}

/// Nor does an Add for an earlier question, or a second one. What a wrong one had started would run beside the last
/// question here, or in its place.
#[test]
fn an_answer_to_another_question_allows_nothing() {
    let r = rig();
    let old = r.ask("claude-code");
    let new = r.ask("claude-code");
    assert_ne!(old.number, new.number);
    r.answer(&old, ConsentChoiceCore::Add);
    r.answer(&new, ConsentChoiceCore::NotNow);
    r.answer(&new, ConsentChoiceCore::Add);
    let last = r.ask("claude-code");
    assert_eq!(r.ran(), Vec::<String>::new());
    r.answer(&last, ConsentChoiceCore::Add);
    let seen = r.host.collect_until("messages on", is_on);
    assert_eq!(notices(&seen), Vec::<&str>::new());
    let adds = r.ran().iter().filter(|c| c.contains(" add ")).count();
    assert_eq!(adds, 1);
}

#[test]
fn an_existing_witty_server_of_the_users_is_never_replaced() {
    for (kind, program, check) in [
        ("claude-code", "claude", CLAUDE_CHECK),
        ("codex", "codex", CODEX_CHECK),
    ] {
        let r = rig();
        r.has_entry(program, USERS_OWN);
        let q = r.ask(kind);
        r.answer(&q, ConsentChoiceCore::Add);
        let told = format!("{:?}", r.host.expect("a notice", is_notice));
        assert!(
            told.contains("already has an MCP server named witty"),
            "{told}"
        );
        assert_eq!(r.ran(), [check]);
        assert_eq!(r.entry(program).unwrap(), USERS_OWN);
        assert_eq!(r.settings(), None);
        assert_eq!(r.answers.items(), []);
    }
}

/// The user put an entry of their own in the place of Witty's while messages were on.
#[test]
fn turning_off_leaves_an_entry_that_is_the_users_now() {
    let r = rig();
    r.turn_on("codex");
    r.ran();
    r.has_entry("codex", USERS_OWN);
    r.until("the reload", |r| r.answers.items()[0].reloaded);
    r.turn_off("codex");
    r.until("the check", |r| {
        r.vendors().ran.iter().any(|(l, _)| l == CODEX_CHECK)
    });
    r.click("codex");
    r.host.expect("the question once all is off", is_asked);
    assert!(!r.ran().contains(&CODEX_REMOVE.to_owned()));
    assert_eq!(r.entry("codex").unwrap(), USERS_OWN);
}

#[test]
fn a_stale_entry_of_wittys_is_replaced() {
    let r = rig();
    r.has_entry("codex", "/old/witty-server mcp codex");
    r.turn_on("codex");
    r.until("the reload", |r| r.answers.items()[0].reloaded);
    let steps = [
        CODEX_CHECK,
        CODEX_REMOVE,
        CODEX_ADD,
        CODEX_CHECK,
        CODEX_RELOAD,
    ];
    assert_eq!(r.ran(), steps);
    // One that is right already is left as it is.
    let r = rig();
    r.has_entry("codex", "/opt/witty/witty-server mcp codex");
    r.turn_on("codex");
    r.until("the reload", |r| r.answers.items()[0].reloaded);
    assert_eq!(r.ran(), [CODEX_CHECK, CODEX_RELOAD]);
}

/// The older entry was removed for the new one, and does not come back.
#[test]
fn a_failed_replacement_says_that_the_older_entry_is_gone() {
    let r = rig();
    r.has_entry("codex", "/old/witty-server mcp codex");
    r.breaks_after(CODEX_ADD, 0, Ok(said(1, "", "Error: the disk is full\n")));
    let told = r.turn_on_in_vain("codex");
    assert!(told.contains("codex: the disk is full"), "{told}");
    assert!(told.contains("Witty's own older entry is gone"), "{told}");
    assert_eq!(r.entry("codex"), None);
    // Not where there was none.
    let r = rig();
    r.breaks_after(CODEX_ADD, 0, Ok(said(1, "", "Error: the disk is full\n")));
    let told = r.turn_on_in_vain("codex");
    assert!(!told.contains("older entry"), "{told}");
}

/// Nobody knows how far it came.
#[test]
fn an_internal_error_says_what_may_be_left() {
    for (kind, _, [add, check, remove]) in KINDS {
        let r = rig();
        r.breaks(add, PANICS);
        let told = r.turn_on_in_vain(kind);
        assert!(told.contains("internal error"), "{told}");
        assert!(told.contains(&format!("{remove}` removes it")), "{told}");
        let settings = told.contains("settings.json may still have Witty's hook");
        assert_eq!(settings, kind == "claude-code", "{told}");

        let r = rig();
        r.turn_on(kind);
        r.breaks(check, PANICS);
        let told = r.turn_off_in_part(kind);
        assert!(told.contains("internal error"), "{told}");
        assert!(told.contains(&format!("{remove}` removes it")), "{told}");
    }
}

/// This Witty has no program to name, so it has no commands to run either.
#[test]
fn turning_off_without_a_setup_says_what_is_left() {
    let answers = MemAnswers::with(&[("codex", ConsentState::Added)]);
    let messaging = HostMessaging {
        consent: Box::new(answers.clone()),
        ..HostMessaging::off()
    };
    let host = start_messaging(
        vec![Arc::new(CodexAdapter::new(None))],
        messaging,
        procs("bash"),
        SHORT,
        &no_hooks(),
    );
    host.send(AgentCmd::TurnMessagesOff {
        adapter: id("codex"),
    });
    let told = format!("{:?}", host.expect("a notice", is_notice));
    assert!(told.contains("Messages are off for Codex, but"), "{told}");
    assert!(told.contains("MCP server named witty"), "{told}");
    assert_eq!(answers.state("codex"), Some(ConsentState::Never));
}

/// A check that did not come to its end says nothing about the entry.
#[test]
fn nothing_is_added_when_the_check_does_not_end() {
    let r = rig();
    r.breaks(CODEX_CHECK, "codex did not finish within 30 s");
    let q = r.ask("codex");
    r.answer(&q, ConsentChoiceCore::Add);
    let told = format!("{:?}", r.host.expect("a notice", is_notice));
    assert!(told.contains("did not finish within 30 s"), "{told}");
    assert_eq!(r.ran(), [CODEX_CHECK]);
}

#[test]
fn a_failed_command_leaves_messages_off() {
    let r = rig();
    r.breaks(CLAUDE_ADD, "claude mcp failed: no");
    let q = r.ask("claude-code");
    r.answer(&q, ConsentChoiceCore::Add);
    let told = format!("{:?}", r.host.expect("a notice", is_notice));
    let words = "Could not turn on messages for Claude Code: claude mcp failed: no";
    assert!(told.contains(words), "{told}");
    assert_eq!((r.settings(), r.answers.items()), (None, vec![]));
}

/// "On" that could not be stored would be off after a restart, with everything still set up.
#[test]
fn an_answer_that_cannot_be_stored_undoes_everything() {
    let r = rig();
    let users = "{\n  \"model\": \"opus\"\n}\n";
    fs::write(&r.fakes.settings, users).unwrap();
    let q = r.ask("claude-code");
    let (written, go) = r.hold_write();
    r.answer(&q, ConsentChoiceCore::Add);
    written.recv_timeout(WAIT).unwrap();
    // That it began is stored.
    r.answers.fail(1);
    go.send(()).unwrap();
    let seen = r.host.collect_until("a notice", is_notice);
    assert!(!seen.iter().any(is_on));
    assert!(notices(&seen)[0].contains("the disk is full"), "{seen:?}");
    assert_eq!(r.entry("claude"), None);
    assert_eq!(r.settings().unwrap(), users);
    r.until("nothing stored", |r| r.answers.items().is_empty());
}

#[test]
fn off_takes_back_all_that_was_added() {
    let mut r = rig();
    let users = "{\n  \"permissions\": {\n    \"allow\": [\n      \"mcp__witty__list_agents\"\n    ]\n  }\n}\n";
    fs::write(&r.fakes.settings, users).unwrap();
    r.turn_on("claude-code");
    r.ran();
    let (told, go) = r.hold();
    r.turn_off("claude-code");
    // At once, before any command has run.
    let seen = r.host.barrier();
    let off = |e: &AgentEvent| matches!(e, AgentEvent::Messaging { on: false, .. });
    assert!(seen.iter().any(off), "{seen:?}");
    assert_eq!(r.answers.state("claude-code"), Some(ConsentState::Never));
    assert_eq!(told.recv_timeout(WAIT).unwrap(), CLAUDE_CHECK);
    go.send(()).unwrap();
    go.send(()).unwrap();
    r.until("the removal", |r| r.entry("claude").is_none());
    assert_eq!(r.settings().unwrap(), users, "the rule was the user's");
    assert_eq!(r.ran(), [CLAUDE_CHECK, CLAUDE_REMOVE]);
}

#[test]
fn what_is_left_after_off_is_said_with_the_command_that_removes_it() {
    let r = rig();
    r.turn_on("claude-code");
    r.breaks(CLAUDE_REMOVE, "claude mcp failed: busy");
    r.turn_off("claude-code");
    let told = format!("{:?}", r.host.expect("a notice", is_notice));
    assert!(
        told.contains("Messages are off for Claude Code, but"),
        "{told}"
    );
    // As the user has to type it.
    let folder = r.dir.path().to_str().unwrap();
    let command = format!("`CLAUDE_CONFIG_DIR={folder} {CLAUDE_REMOVE}` removes it");
    assert!(told.contains(&command), "{told}");
    assert!(
        !r.settings().unwrap().contains("--wait;"),
        "the rest is gone"
    );
    assert_eq!(r.answers.state("claude-code"), Some(ConsentState::Never));
}

/// The user changes their mind while the commands run: nothing of it stays, and the later wish holds.
#[test]
fn off_while_it_is_turned_on_and_on_while_it_is_turned_off() {
    let mut r = rig();
    let q = r.ask("claude-code");
    let (told, go) = r.hold();
    r.answer(&q, ConsentChoiceCore::Add);
    told.recv_timeout(WAIT).unwrap();
    r.turn_off("claude-code");
    r.click("claude-code");
    let seen = r.host.barrier();
    assert!(!seen.iter().any(|e| is_on(e) || is_asked(e)), "{seen:?}");
    for _ in 0..10 {
        go.send(()).unwrap();
    }
    let seen = r.host.collect_until("the question", is_asked);
    assert!(!seen.iter().any(is_on), "{seen:?}");
    assert_eq!((r.entry("claude"), r.settings()), (None, None));
}

#[test]
fn refusing_messages_leaves_activity_hooks_alone() {
    let r = rig_with(&[], MemStore::default());
    r.agent(1, "claude", 1);
    r.host.expect("the hooks' question", is_consent_needed);
    r.host.send(add(id("claude-code")));
    r.until("the hooks", |r| r.settings().is_some());
    let hooks = r.settings();
    let q = r.ask("claude-code");
    r.answer(&q, ConsentChoiceCore::Never);
    r.until("the answer", |r| {
        r.answers.state("claude-code") == Some(ConsentState::Never)
    });
    assert_eq!(r.settings(), hooks);
    assert_eq!(r.hooks.items(), [(id("claude-code"), ConsentState::Added)]);
    assert_eq!(r.ran(), Vec::<String>::new());
}

#[test]
fn refusing_the_activity_hooks_leaves_messages_alone() {
    let mut r = rig_with(&[], MemStore::default());
    r.turn_on("claude-code");
    let messages = r.settings();
    r.agent(1, "claude", 2000);
    r.host.expect("the hooks' question", is_consent_needed);
    r.host.send(AgentCmd::Consent {
        adapter: id("claude-code"),
        choice: ConsentChoiceCore::Never,
    });
    r.host.barrier();
    assert_eq!(r.settings(), messages);
    assert_eq!(r.answers.state("claude-code"), Some(ConsentState::Added));
}

/// The one that the user asked for takes the place of the other, whose Add then does nothing.
#[test]
fn two_questions_for_a_kind_never_wait_at_once() {
    let mut r = rig_with(&[], MemStore::default());
    r.agent(1, "claude", 1);
    r.host.expect("the hooks' question", is_consent_needed);
    let q = r.ask("claude-code");
    r.host.send(add(id("claude-code")));
    // Another agent of the kind does not bring it back while this one waits.
    r.agent(2, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(|e| is_consent_needed(e) || is_asked(e)));
    assert_eq!(r.settings(), None);
    r.answer(&q, ConsentChoiceCore::NotNow);
    r.agent(3, "claude", 1);
    r.host
        .expect("the hooks' question again", is_consent_needed);
}

#[test]
fn the_offer_comes_with_the_second_agent_and_once() {
    let mut r = rig();
    r.agent(1, "claude", 1);
    let seen = r.host.barrier();
    assert!(
        !seen.iter().any(is_asked),
        "one agent has nobody to write to"
    );
    r.agent(2, "codex", 1);
    let q = asked(r.host.expect("the offer", is_asked));
    assert_eq!(
        (q.ask, q.adapter.as_str()),
        (AskedIn::Terminal(t(2)), "codex")
    );
    // Not while that one waits, and the other kind once it is answered.
    r.agent(3, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked));
    r.answer(&q, ConsentChoiceCore::NotNow);
    let next = asked(r.host.expect("the other offer", is_asked));
    assert_eq!(next.adapter, "claude-code");
    r.answer(&next, ConsentChoiceCore::NotNow);
    r.agent(4, "codex", 1);
    r.agent(5, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked), "each kind once");
    // Who clicks is asked all the same.
    r.ask("codex");
}

#[test]
fn no_offer_comes_after_a_never_nor_beside_the_question_about_hooks() {
    let mut r = rig_with(&[("codex", ConsentState::Never)], no_hooks());
    r.agent(1, "codex", 1);
    r.agent(2, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked), "Codex takes no part");
    r.agent(3, "claude", 1);
    let q = asked(r.host.expect("the offer", is_asked));
    assert_eq!(q.adapter, "claude-code");
    r.answer(&q, ConsentChoiceCore::Never);
    r.restart();
    r.agent(1, "claude", 1);
    r.agent(2, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked), "never again");

    let mut r = rig_with(&[], MemStore::default());
    r.agent(1, "claude", 1);
    r.agent(2, "claude", 1);
    let seen = r.host.barrier();
    assert!(seen.iter().any(is_consent_needed));
    assert!(!seen.iter().any(is_asked), "one question at a time");
    r.host.send(AgentCmd::Consent {
        adapter: id("claude-code"),
        choice: ConsentChoiceCore::NotNow,
    });
    r.host.expect("the offer after it", is_asked);
}

/// No window could show it.
#[test]
fn an_offer_that_was_dropped_can_come_again() {
    let mut r = rig();
    r.agent(1, "codex", 1);
    r.agent(2, "codex", 1);
    let q = asked(r.host.expect("the offer", is_asked));
    r.host.send(AgentCmd::MessagesConsentDropped {
        adapter: id("codex"),
        question: q.number,
    });
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked));
    r.answer(&q, ConsentChoiceCore::Add);
    r.agent(3, "codex", 1);
    r.host.expect("the offer again", is_asked);
    assert_eq!(
        r.ran(),
        Vec::<String>::new(),
        "the dropped one allows nothing"
    );
}

#[test]
fn off_is_remembered_after_a_restart() {
    let mut r = rig();
    r.turn_on("claude-code");
    // The disk is full for a while. The user is told once, and it is saved without them.
    r.answers.fail(3);
    r.turn_off("claude-code");
    let told = format!("{:?}", r.host.expect("a notice", is_notice));
    assert!(
        told.contains("Could not save that messages are off"),
        "{told}"
    );
    r.until("the save", |r| {
        r.answers.state("claude-code") == Some(ConsentState::Never)
    });
    let seen = r.host.barrier();
    assert_eq!(notices(&seen), Vec::<&str>::new());
    r.restart();
    r.agent(1, "claude", 1);
    r.agent(2, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(|e| is_on(e) || is_asked(e)), "{seen:?}");
}

/// The last try is made when the host ends.
#[test]
fn off_is_saved_as_the_host_stops() {
    let dir = tempfile::tempdir().unwrap();
    let answers = MemAnswers::with(&[("codex", ConsentState::Added)]);
    let codex = CodexAdapter::new(Some(dir.path().into()));
    let messaging = HostMessaging {
        consent: Box::new(answers.clone()),
        ..HostMessaging::off()
    };
    let mut cfg = SHORT;
    cfg.save_retry = Duration::from_secs(3600);
    let mut host = start_messaging(
        vec![Arc::new(codex)],
        messaging,
        procs("bash"),
        cfg,
        &no_hooks(),
    );
    // The start saves too.
    host.barrier();
    // What is left is saved too.
    answers.fail(2);
    host.send(AgentCmd::TurnMessagesOff {
        adapter: id("codex"),
    });
    host.barrier();
    assert_eq!(answers.state("codex"), Some(ConsentState::Added));
    drop(host);
    assert_eq!(answers.state("codex"), Some(ConsentState::Never));
}

#[test]
fn open_claude_sessions_need_a_restart_and_new_ones_do_not() {
    let mut r = rig();
    r.agent(1, "claude", 999);
    r.turn_on("claude-code");
    let told = format!("{:?}", r.host.expect("a notice", is_notice));
    assert!(
        told.contains("Messages are on for Claude Code. 1 open session needs a restart"),
        "{told}"
    );
    r.agent(2, "claude", 1000);
    let seen = r.host.barrier();
    assert_eq!(restarts(&seen), []);
    // The same after a restart of Witty, but not after one of the machine: its clock began again.
    r.restart();
    r.agent(1, "claude", 999);
    r.agent(2, "claude", 1000);
    let seen = r.host.barrier();
    assert_eq!(restarts(&seen), [(1, true)]);
    r.turn_off("claude-code");
    let seen = r.host.barrier();
    assert_eq!(restarts(&seen), [(1, false)], "nothing to restart for");
    r.until("the removal", |r| r.entry("claude").is_none());
    r.turn_on("claude-code");
    r.procs.set_clock("another boot", 5);
    r.restart();
    r.agent(1, "claude", 3);
    let seen = r.host.barrier();
    assert_eq!(restarts(&seen), []);
}

/// Turned off and on again: a session that has Witty's server from before has the tools still.
#[test]
fn an_open_session_that_runs_wittys_server_needs_no_restart() {
    for (argv, spared) in [
        (&["mcp", "claude-code"], true),
        (&["mcp", "codex"], false),
        (&["hook", "claude-code"], false),
    ] {
        let mut r = rig();
        r.agent(1, "claude", 900);
        let server = ForegroundProcess {
            argv: ["/an/older/witty-server"]
                .iter()
                .chain(argv)
                .map(|a| (*a).to_owned())
                .collect(),
            ..process(9101, "witty-server")
        };
        r.procs.spawn(9001, server);
        let mut seen = r.turn_on("claude-code");
        r.rest();
        seen.extend(r.host.barrier());
        assert_eq!(restarts(&seen).is_empty(), spared, "{argv:?}: {seen:?}");
        assert_eq!(notices(&seen).is_empty(), spared, "{seen:?}");
    }
}

/// The shared Codex server takes the new configuration to its sessions; one with a server of its own does not hear of
/// it, and none does if that fails.
#[test]
fn a_reload_spares_codex_sessions_the_restart() {
    let alone = || {
        let mut p = process(9002, "codex");
        p.argv.push("--no-daemon".into());
        p
    };
    let r = rig();
    r.agent(1, "codex", 1);
    r.agent_is(2, alone());
    let q = asked(r.host.expect("the offer", is_asked));
    r.answer(&q, ConsentChoiceCore::Add);
    let seen = r.host.collect_until("a notice", is_notice);
    assert_eq!(restarts(&seen), [(2, true)]);

    let r = rig();
    r.breaks(CODEX_RELOAD, "codex ended without an answer");
    r.agent(1, "codex", 1);
    r.turn_on("codex");
    let seen = r.host.collect_until("a notice", is_notice);
    assert_eq!(restarts(&seen), [(1, true)]);
    assert_eq!(
        r.answers.state("codex"),
        Some(ConsentState::Added),
        "on all the same"
    );
}

#[test]
fn a_terminal_that_ended_is_not_asked_about() {
    let mut r = rig();
    r.agent(1, "codex", 1);
    r.host.send(AgentCmd::TerminalEnded {
        terminal: TerminalId::from(1),
    });
    r.agent(2, "codex", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked));
}
