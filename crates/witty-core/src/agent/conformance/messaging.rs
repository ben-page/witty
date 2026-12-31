//! What an adapter's part in messages between agents must meet.

use crate::agent::{
    AgentMessaging, AgentSessionId, CallerId, CommandOutput, ForegroundProcess, MCP_SERVER_NAME,
    MESSAGE_NOTICE, MessagingSettings, SetupEntry,
};

/// Session ids that a program would take for an option.
const OPTION_IDS: [&str; 3] = ["-", "-h", "--last"];
/// Stands for every text of the agent's own that must not get into a wake.
const AGENTS_TEXT: &str = "Level-map";

/// An agent that has a text of its own in every place.
fn agent() -> ForegroundProcess {
    ForegroundProcess {
        pid: 7,
        name: AGENTS_TEXT.into(),
        argv: vec!["agent".into(), AGENTS_TEXT.into()],
        env: vec![("AGENT_HOME".into(), AGENTS_TEXT.into())],
        open_files: vec![format!("/state/{AGENTS_TEXT}")],
        ..ForegroundProcess::default()
    }
}

/// Asserts that an adapter's messaging meets its contract: its answers are steady; an adapter that waits has no command;
/// any other has one for a session with a UUID, none for an id that reads as an option, and the command has the notice as
/// one whole argument, the same words around it for every agent, and no text of the agent's own. What turns messages on
/// is held to [`MessagingSettings`]'s contract too.
pub(super) fn messaging_conformance(m: &dyn AgentMessaging) {
    setup_conformance(m);
    wake_conformance(m);
}

fn wake_conformance(m: &dyn AgentMessaging) {
    let caller = |c: CallerId| matches!(c, CallerId::Session);
    let first = (caller(m.caller()), m.waits());
    assert_eq!(
        (caller(m.caller()), m.waits()),
        first,
        "messaging must answer the same on every call"
    );
    let session = |id: &str| AgentSessionId::new(id).unwrap_or_else(|e| panic!("{id}: {e}"));
    let (one, other) = (
        session("01234567-89ab-7def-8012-3456789abcde"),
        session("01234567-89ab-7def-8012-3456789abcdf"),
    );
    let named = agent();
    if m.waits() {
        for process in [None, Some(&named)] {
            assert_eq!(
                m.wake(&one, process, MESSAGE_NOTICE),
                None,
                "an adapter that waits has no command to wake its agent"
            );
        }
        return;
    }
    for id in OPTION_IDS {
        assert_eq!(
            m.wake(&session(id), None, MESSAGE_NOTICE),
            None,
            "a session id that is not safe on a command line must have no command: {id:?}"
        );
    }
    // The words around the program, the session and the notice.
    let words = |id: &AgentSessionId, process, notice: &str| -> Vec<String> {
        let argv = m
            .wake(id, process, notice)
            .unwrap_or_else(|| panic!("no command to wake {id}"));
        assert!(
            argv.first()
                .is_some_and(|p| !p.is_empty() && !p.starts_with('-')),
            "a wake must start with a program: {argv:?}"
        );
        let whole = argv[1..].iter().filter(|a| *a == notice).count();
        assert_eq!(
            whole, 1,
            "the notice must be one whole argument, once: {argv:?}"
        );
        argv[1..]
            .iter()
            .map(|a| match a {
                a if a == notice => "<notice>".to_owned(),
                a => a.replace(id.as_str(), "<session>"),
            })
            .collect()
    };
    let expected = words(&one, None, MESSAGE_NOTICE);
    for (id, process, notice) in [
        (&other, None, MESSAGE_NOTICE),
        (&one, Some(&named), MESSAGE_NOTICE),
        (&one, Some(&named), "another notice"),
    ] {
        assert_eq!(
            words(id, process, notice),
            expected,
            "a wake must hold nothing of the agent's but its program and its session"
        );
    }
}

/// Asserts that what turns messages on names only the agent's program and Witty's own words, that no output but Witty's
/// own entry passes for one nor a failed check for the word that there is none, and that a session that reads as an option never gets into the command that starts the
/// agent again.
fn setup_conformance(m: &dyn AgentMessaging) {
    let named = agent();
    let setup = m.setup(None);
    assert_eq!(m.setup(None), setup, "setup must answer the same");
    if let Some(setup) = &setup {
        let other = m.setup(Some(&named)).unwrap_or_else(|| {
            panic!("setup must not depend on an agent that runs");
        });
        let commands = |s: &crate::agent::MessagingSetup| {
            let c = &s.commands;
            [c.add.clone(), c.check.clone(), c.remove.clone()]
        };
        for (mine, other) in commands(setup).iter().zip(commands(&other)) {
            assert!(
                mine.first()
                    .is_some_and(|p| !p.is_empty() && !p.starts_with('-')),
                "a setup command must start with a program: {mine:?}"
            );
            assert!(
                mine.iter().any(|a| a == MCP_SERVER_NAME),
                "a setup command must name Witty's entry: {mine:?}"
            );
            assert_eq!(
                mine[1..],
                other[1..],
                "a setup command must have nothing of an agent's but its program"
            );
        }
        assert!(
            !setup.entry.command.is_empty() && setup.commands.add.ends_with(&setup.entry.command),
            "the command that adds the entry must end with the entry's: {setup:?}"
        );
        assert_eq!(setup.entry, other.entry);
        assert_eq!(setup.settings, other.settings);
        assert_eq!(setup.after, other.after);
        assert_eq!(
            setup.settings.is_some(),
            m.settings().is_some(),
            "a settings change needs both its text and what makes it"
        );
        if let (Some(text), Some(settings)) = (&setup.settings, m.settings()) {
            assert!(!text.path.is_empty() && !text.addition.trim().is_empty());
            settings_conformance(settings);
        }
    }
    for output in [
        "",
        "{}",
        "[]",
        "witty",
        "\u{1b}[1mwitty:\n  Command: x\n  Args:",
        "{\"a\":",
    ] {
        for code in [0, 1, 2] {
            for (stdout, stderr) in [(output, ""), ("", output)] {
                let said = CommandOutput {
                    code,
                    stdout: stdout.to_owned(),
                    stderr: stderr.to_owned(),
                };
                let entry = m.setup_entry(&said);
                assert!(
                    matches!(
                        entry,
                        SetupEntry::Other | SetupEntry::Hidden | SetupEntry::Unclear
                    ),
                    "what does not read as an entry of Witty's or as none must be left alone: {said:?} is {entry:?}"
                );
                assert!(
                    code == 0 || entry == SetupEntry::Unclear,
                    "a failed check tells nothing: {said:?} is {entry:?}"
                );
            }
        }
    }
    for id in OPTION_IDS {
        let restart = m.restart(AgentSessionId::new(id).ok().as_ref());
        assert_eq!(
            restart,
            m.restart(None),
            "a session id that is not safe on a command line must not be on it: {id:?}"
        );
        assert!(restart.first().is_some_and(|p| !p.is_empty()));
    }
}

/// Asserts that adding is complete and repeatable, and that removing gives back what was there.
fn settings_conformance(s: &dyn MessagingSettings) {
    for bad in [&b"not json"[..], b"[1]"] {
        assert!(s.add(Some(bad)).is_err() && s.remove(bad, &[]).is_err());
        assert!(!s.is_added(Some(bad)));
        let _ = s.users_rules(Some(bad), &[]);
    }
    assert!(!s.is_added(None), "an absent file has nothing");
    let mut current = None;
    for _ in 0..2 {
        let added = s
            .add(current.as_deref())
            .unwrap_or_else(|e| panic!("add must accept an absent file and its own output: {e}"));
        assert!(s.is_added(Some(&added)), "what add writes must be added");
        assert!(
            current.is_none_or(|before| before == added),
            "adding twice must change nothing"
        );
        current = Some(added);
    }
    let added = current.unwrap_or_default();
    let removed = s
        .remove(&added, &[])
        .unwrap_or_else(|e| panic!("remove must accept what add wrote: {e}"));
    assert!(!s.is_added(Some(&removed)));
    assert_eq!(
        s.remove(&removed, &[]).ok(),
        Some(removed),
        "removing twice must change nothing"
    );
}
