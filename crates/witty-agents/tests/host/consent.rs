use std::fs;

use witty_agents::{AgentCmd, CLAUDE_CODE_ID};
use witty_core::{AdapterId, AgentIntegration, ConsentChoiceCore};
use witty_core::{AgentEvent, ConsentState, ConsentStore, StoreError};

use crate::scripted::*;
use crate::support::*;

#[test]
fn consent_needed_once_and_never_persists() {
    let fx = fixture();
    let store = MemStore::default();
    let mut h = fx.start(&store, None, procs("claude"));
    h.claude_in(1);
    let ev = h.expect("ConsentNeeded", |e| {
        matches!(e, AgentEvent::ConsentNeeded { .. })
    });
    let integration = fx.adapter().global_integration().unwrap();
    assert_eq!(integration.path, fx.settings().to_str().unwrap());
    assert_eq!(
        ev,
        AgentEvent::ConsentNeeded {
            terminal: t(1),
            adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
            agent_name: "Claude Code".into(),
            integration,
            file_exists: false,
        }
    );
    // A second claude in the same server run is not asked about again.
    h.claude_in(2);
    let seen = h.barrier();
    assert!(
        seen.iter()
            .any(|e| matches!(e, AgentEvent::Detected { terminal, .. } if *terminal == t(2))),
        "{seen:?}"
    );
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, AgentEvent::ConsentNeeded { .. })),
        "{seen:?}"
    );

    // "Not now" is remembered in memory only.
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::NotNow,
    });
    h.barrier();
    assert_eq!(store.items(), Vec::new());

    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::Never,
    });
    h.barrier();
    assert_eq!(
        store.items(),
        vec![(AdapterId::new(CLAUDE_CODE_ID).unwrap(), ConsentState::Never)]
    );
    drop(h);

    // A restarted server never asks.
    let mut h = fx.start(&store, None, procs("claude"));
    h.claude_in(1);
    let seen = h.barrier();
    assert!(
        seen.iter()
            .any(|e| matches!(e, AgentEvent::Detected { terminal, .. } if *terminal == t(1))),
        "{seen:?}"
    );
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, AgentEvent::ConsentNeeded { .. })),
        "{seen:?}"
    );
    assert!(!fx.settings().exists(), "nothing was written");
}

/// A stored `Added` whose hooks are no longer in the file (the user removed them, or Witty
/// moved) asks again instead of writing silently; one whose hooks are there asks nothing.
#[test]
fn added_but_missing_integration_asks_again() {
    let fx = fixture();
    let store = MemStore::default();
    store
        .save(&[(AdapterId::new(CLAUDE_CODE_ID).unwrap(), ConsentState::Added)])
        .unwrap();
    fs::write(fx.settings(), "{}\n").unwrap();
    let h = fx.start(&store, None, procs("claude"));
    h.claude_in(1);
    h.expect("ConsentNeeded", |e| {
        matches!(e, AgentEvent::ConsentNeeded { .. })
    });
    assert_eq!(fs::read(fx.settings()).unwrap(), b"{}\n");
    drop(h);

    let applied = fx.adapter().apply_integration(Some(b"{}")).unwrap();
    fs::write(fx.settings(), &applied).unwrap();
    let mut h = fx.start(&store, None, procs("claude"));
    h.claude_in(1);
    let seen = h.barrier();
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, AgentEvent::ConsentNeeded { .. })),
        "{seen:?}"
    );
}

/// An `Add` with no question pending (none asked in this run, or already answered) writes
/// nothing: only an answer to the dialog may change the user's settings.
#[test]
fn consent_add_needs_a_pending_question() {
    let fx = fixture();
    let store = MemStore::default();
    let mut h = fx.start(&store, None, procs("claude"));
    let add = AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::Add,
    };
    h.expect("Messaging", is_messaging);
    h.send(add.clone());
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");
    assert!(!fx.settings().exists(), "no question was asked");
    assert_eq!(store.items(), Vec::new());

    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::NotNow,
    });
    h.send(add);
    h.barrier();
    assert!(!fx.settings().exists(), "the question was answered Not now");
    assert_eq!(store.items(), Vec::new());
}

/// A failed Add clears the "asked" mark: the next detection by process asks again in the same
/// run, and once the file is fixed the Add succeeds.
#[test]
fn a_failed_add_is_asked_again() {
    let fx = fixture();
    let store = MemStore::default();
    fs::write(fx.settings(), b"{ \"hooks\": not json").unwrap();
    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
    h.expect("a Notice", is_notice);
    fs::write(fx.settings(), "{}\n").unwrap();

    h.claude_in(2);
    h.expect("ConsentNeeded again", is_consent_needed);
    h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");
    let written = fs::read(fx.settings()).unwrap();
    assert!(fx.adapter().integration_present(Some(&written)));
    assert_eq!(
        store.items(),
        vec![(AdapterId::new(CLAUDE_CODE_ID).unwrap(), ConsentState::Added)]
    );
}

/// Two failed Adds and an edit while the third offer is open. Only a fresh
/// offer for the corrected file can write it and make a backup.
#[test]
fn repeated_failed_adds_then_a_good_one() {
    let fx = fixture();
    let store = MemStore::default();
    fs::write(fx.settings(), b"{ \"hooks\": not json").unwrap();
    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    for n in 2..=3 {
        h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
        h.expect("a Notice", is_notice);
        h.claude_in(n);
        h.expect("ConsentNeeded again", is_consent_needed);
    }
    fs::write(fx.settings(), "{}\n").unwrap();
    h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
    h.expect("the file changed since the offer", is_notice);
    assert_eq!(fs::read(fx.settings()).unwrap(), b"{}\n");
    assert_eq!(
        backups(&fx.config, "settings.json"),
        Vec::<std::path::PathBuf>::new()
    );
    h.ask_consent(4);
    h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");
    assert_eq!(
        store.items(),
        vec![(AdapterId::new(CLAUDE_CODE_ID).unwrap(), ConsentState::Added)]
    );
    assert_eq!(backups(&fx.config, "settings.json").len(), 1);
}

/// "Not now" after a failed Add and its second question stays quiet.
#[test]
fn not_now_after_a_failed_add_stays_quiet() {
    let fx = fixture();
    let store = MemStore::default();
    fs::write(fx.settings(), b"{ \"hooks\": not json").unwrap();
    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
    h.expect("a Notice", is_notice);
    h.claude_in(2);
    h.expect("ConsentNeeded again", is_consent_needed);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::NotNow,
    });
    h.claude_in(3);
    let seen = h.barrier();
    assert!(!seen.iter().any(is_consent_needed), "{seen:?}");
    assert_eq!(store.items(), Vec::new());
}

/// A "Not now" with no question pending (a second window answering after a failed Add) still
/// stops questions for the run.
#[test]
fn a_stale_not_now_after_a_failed_add_stays_quiet() {
    let fx = fixture();
    let store = MemStore::default();
    fs::write(fx.settings(), b"{ \"hooks\": not json").unwrap();
    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
    h.expect("a Notice", is_notice);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::NotNow,
    });
    h.claude_in(2);
    let seen = h.barrier();
    assert!(!seen.iter().any(is_consent_needed), "{seen:?}");
    assert_eq!(store.items(), Vec::new());
}

/// The failed Add of a panicking adapter is asked again too, and the question is pending once:
/// a second Add without a new question writes nothing.
#[test]
fn a_panicking_apply_is_asked_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let id = AdapterId::new("s1").unwrap();
    let scripted = Scripted::new("s1")
        .offering(&path)
        .panics_on(Call::ApplyIntegration, 1);
    let mut h = scripted_host(vec![scripted]);
    h.ask_consent(1);
    h.send(add(id.clone()));
    h.expect("a Notice", is_notice);
    h.send(add(id.clone()));
    h.barrier();
    assert!(!path.exists(), "an Add with no pending question is ignored");

    h.claude_in(2);
    h.expect("ConsentNeeded again", is_consent_needed);
    h.send(add(id));
    h.barrier();
    assert!(path.exists(), "the second Add wrote");
}

fn dropped() -> AgentCmd {
    AgentCmd::ConsentDropped {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
    }
}

/// #634: a question the server dropped unanswered (its terminal exited before any window
/// answered) counts as not asked: the next detection by process asks again, once.
#[test]
fn a_dropped_question_is_asked_again() {
    let fx = fixture();
    let store = MemStore::default();
    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    h.send(dropped());
    h.claude_in(2);
    let ev = h.expect("ConsentNeeded again", is_consent_needed);
    assert!(
        matches!(ev, AgentEvent::ConsentNeeded { terminal, .. } if terminal == t(2)),
        "{ev:?}"
    );
    // Asked again, and pending again: one question per run until it is dropped again.
    h.claude_in(3);
    let seen = h.barrier();
    assert!(!seen.iter().any(is_consent_needed), "{seen:?}");
    h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
    h.barrier();
    let written = fs::read(fx.settings()).unwrap();
    assert!(fx.adapter().integration_present(Some(&written)));
}

/// A drop never undoes an answer: after Not now, or after an Add whose hooks the user then
/// removed (only "asked this run" stops that question), a drop asks nothing.
#[test]
fn a_drop_after_an_answer_asks_nothing() {
    let fx = fixture();
    let store = MemStore::default();
    let mut h = fx.start(&store, None, procs("claude"));
    // Smoke step only: a drop with no question asked must not stop the first question.
    h.send(dropped());
    h.claude_in(1);
    h.expect("the first question", is_consent_needed);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::NotNow,
    });
    h.send(dropped());
    h.claude_in(2);
    let seen = h.barrier();
    assert!(!seen.iter().any(is_consent_needed), "Not now: {seen:?}");
    drop(h);

    let store = MemStore::default();
    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
    h.barrier();
    let written = fs::read(fx.settings()).unwrap();
    assert!(fx.adapter().integration_present(Some(&written)));
    fs::write(fx.settings(), "{}\n").unwrap();
    h.send(dropped());
    h.claude_in(2);
    let seen = h.barrier();
    assert!(!seen.iter().any(is_consent_needed), "Add: {seen:?}");
}

#[test]
fn the_memory_consent_store_meets_the_store_contract() {
    use witty_core::conformance::{Retention, consent_store_conformance};
    consent_store_conformance(MemStore::default, Retention::Keeps);
}

/// Refuses every save as a store file from a newer build refuses it.
struct NewerStore;

impl ConsentStore for NewerStore {
    fn load(&self) -> Result<Vec<(AdapterId, ConsentState)>, StoreError> {
        Ok(Vec::new())
    }
    fn save(&self, _: &[(AdapterId, ConsentState)]) -> Result<(), StoreError> {
        Err(StoreError::Newer {
            path: "consent.json".into(),
            found: 9,
            supported: 1,
        })
    }
}

/// A Never the store refuses to keep tells the user it may be asked again after a restart; a
/// Not now, which never saves, says nothing.
#[test]
fn a_never_that_cannot_be_saved_gives_a_notice() {
    let fx = fixture();
    let mut h = fx.start_storing(Box::new(NewerStore), procs("claude"));
    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::NotNow,
    });
    let seen = h.barrier();
    assert!(!seen.iter().any(is_notice), "{seen:?}");

    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::Never,
    });
    let seen = h.barrier();
    let refused = StoreError::Newer {
        path: "consent.json".into(),
        found: 9,
        supported: 1,
    }
    .to_string();
    assert!(
        matches!(seen.as_slice(), [AgentEvent::Notice(n)]
            if n.contains("Claude Code") && n.contains(&refused)),
        "{seen:?}"
    );
}

pub(crate) fn codex_host(
    home: &std::path::Path,
    store: &MemStore,
) -> (Host, std::sync::Arc<witty_agents::CodexAdapter>) {
    use std::sync::Arc;
    use witty_agents::{CodexAdapter, GenericAdapter};
    let a = Arc::new(
        CodexAdapter::new(Some(home.to_owned()))
            .with_hook_command(HOOK_COMMAND.map(String::from).to_vec()),
    );
    let host = start_adapters(
        vec![a.clone(), Arc::new(GenericAdapter::new())],
        store,
        None,
        Box::new(procs("codex")),
        SHORT,
    );
    (host, a)
}

#[test]
fn codex_profile_needs_a_local_process_to_offer_hooks_and_consent_to_edit() {
    use witty_core::AgentAdapter;
    let dir = tempfile::tempdir().unwrap();
    let store = MemStore::default();
    let (mut h, a) = codex_host(dir.path(), &store);
    h.send(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: None,
        profile_adapter: Some(a.id()),
    });
    h.send(add(a.id()));
    assert!(!h.barrier().iter().any(is_consent_needed));
    assert!(!dir.path().join("hooks.json").exists());
    h.send(AgentCmd::Foreground {
        terminal: t(1),
        pid: Some(std::process::id()),
        shell: false,
    });
    let seen = h.barrier();
    assert!(!dir.path().join("hooks.json").exists());
    assert!(
        seen.contains(&AgentEvent::ConsentNeeded {
            terminal: t(1),
            adapter: a.id(),
            agent_name: a.display_name(),
            integration: a.global_integration().unwrap(),
            file_exists: false,
        }),
        "{seen:?}"
    );
    h.send(AgentCmd::Consent {
        adapter: a.id(),
        choice: ConsentChoiceCore::Never,
    });
    h.send(add(a.id()));
    h.barrier();
    assert_eq!(store.items(), [(a.id(), ConsentState::Never)]);
    assert!(!dir.path().join("hooks.json").exists());
}

#[test]
fn codex_add_replaces_only_stale_and_duplicate_witty_commands() {
    use witty_core::AgentAdapter;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.json");
    let (mut h, a) = codex_host(dir.path(), &MemStore::default());
    let integration = a.global_integration().unwrap();
    let stale: serde_json::Value =
        serde_json::from_str(&integration.addition.replace("/opt/witty/", "/old/")).unwrap();
    let stale_group = &stale["hooks"]["Stop"][0];
    let user = "printf '%s' 'witty-server hook'";
    let current = serde_json::json!({"hooks":{"Stop":[
        {"hooks":[{"type":"command","command":user}]},
        stale_group, stale_group
    ]}});
    fs::write(&path, current.to_string()).unwrap();
    h.claude_in(1);
    assert!(h.barrier().iter().any(is_consent_needed));
    h.send(add(a.id()));
    assert!(!h.barrier().iter().any(is_notice));
    let after: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let expected: serde_json::Value = serde_json::from_str(&integration.addition).unwrap();
    assert_eq!(
        after["hooks"]["Stop"],
        serde_json::json!([current["hooks"]["Stop"][0], expected["hooks"]["Stop"][0]])
    );
}
