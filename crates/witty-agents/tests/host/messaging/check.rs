//! What Witty makes of the answer of an agent's own command about the entry named `witty`.

use witty_core::ConsentState;

use super::rig::*;
use super::vendors::*;

/// A check that fails says nothing about the entry, and Codex's `add` would write over the user's own.
#[test]
fn a_failed_check_stops_turning_on_before_any_change() {
    for (kind, program, [_, check, _]) in KINDS {
        for (broken, why) in [
            (bad_config(program), "config"),
            (bad_usage(), "does not understand"),
            (said(1, "", "witty is not configured\n"), "not configured"),
        ] {
            let r = rig();
            r.has_entry(program, USERS_OWN);
            r.breaks_after(check, 0, Ok(broken));
            let told = r.turn_on_in_vain(kind);
            assert!(told.contains("Could not turn on messages"), "{told}");
            assert!(told.contains(why), "{told}");
            assert_eq!(r.ran(), [check], "{told}");
            assert_eq!(r.entry(program).unwrap(), USERS_OWN);
            assert_eq!((r.settings(), r.answers.items()), (None, vec![]));
        }
    }
}

/// The entry is added and nothing can be seen of it any more: the user hears that it may be there, and how it goes.
#[test]
fn a_check_that_fails_after_a_good_add_says_what_may_be_left() {
    for (kind, program, [add, check, remove]) in KINDS {
        for broken in [bad_config(program), bad_usage()] {
            let r = rig();
            r.breaks_after(check, 1, Ok(broken));
            let told = r.turn_on_in_vain(kind);
            assert!(told.contains("may still be set up"), "{told}");
            assert!(told.contains(&format!("{remove}` removes it")), "{told}");
            assert_eq!(r.ran(), [check, add, check, check]);
            assert!(r.entry(program).is_some());
        }
    }
}

#[test]
fn a_failed_check_while_turning_off_says_what_may_be_left() {
    for (kind, program, [_, check, remove]) in KINDS {
        for broken in [bad_config(program), bad_usage()] {
            let r = rig();
            r.turn_on(kind);
            r.breaks_after(check, 0, Ok(broken));
            let told = r.turn_off_in_part(kind);
            assert!(told.contains("Messages are off for"), "{told}");
            assert!(told.contains("may still be set up"), "{told}");
            assert!(told.contains(&format!("{remove}` removes it")), "{told}");
            assert!(!r.ran().iter().any(|c| c == remove));
            assert_eq!(r.answers.state(kind), Some(ConsentState::Never));
        }
    }
}

/// Right after its own `add`, an entry that Witty cannot call its own is no reason to say that all is as it was.
#[test]
fn an_unknown_entry_after_an_add_is_said() {
    let r = rig();
    let http = r#"{"name":"witty","enabled":true,"transport":{"type":"streamable_http","url":"https://example.com"}}"#;
    r.breaks_after(CODEX_CHECK, 1, Ok(said(0, http, "")));
    let told = r.turn_on_in_vain("codex");
    assert!(told.contains("not recognise"), "{told}");
    assert!(
        told.contains(&format!("{CODEX_REMOVE}` removes it")),
        "{told}"
    );
    assert!(!r.ran().contains(&CODEX_REMOVE.to_owned()));
}

/// A warning on the other output does not make Witty's own entry another's.
#[test]
fn a_warning_beside_the_entry_does_not_stop_it() {
    let r = rig();
    r.has_entry("codex", "/opt/witty/witty-server mcp codex");
    let mut shown = r.vendors().codex(&["get", "witty", "--json"]);
    shown.stderr = "WARNING: an old key in config.toml\n".to_owned();
    r.breaks_after(CODEX_CHECK, 0, Ok(shown));
    r.turn_on("codex");
}

/// Claude Code shows an entry of the folder's in the place of the user's, so nothing can be told of that one.
#[test]
fn an_entry_of_another_scope_stops_it() {
    let local = |command: &str| Entry {
        scope: LOCAL_SCOPE,
        ..Entry::new(command)
    };
    let like_ours = "/opt/witty/witty-server mcp claude-code";
    for command in [like_ours, USERS_OWN] {
        let r = rig();
        r.has("claude", local(command));
        let told = r.turn_on_in_vain("claude-code");
        assert!(told.contains("in another scope"), "{told}");
        assert_eq!(r.ran(), [CLAUDE_CHECK]);
        assert_eq!((r.settings(), r.answers.items()), (None, vec![]));

        let r = rig();
        r.turn_on("claude-code");
        r.ran();
        r.has("claude", local(command));
        let told = r.turn_off_in_part("claude-code");
        assert!(told.contains("in another scope"), "{told}");
        assert!(
            told.contains(&format!("{CLAUDE_REMOVE}` removes it")),
            "{told}"
        );
        assert_eq!(r.ran(), [CLAUDE_CHECK]);
    }
}

/// The user switched the entry off in Codex: it is never switched on without a word, and still goes with the rest.
#[test]
fn an_entry_that_is_switched_off_stays_so() {
    let ours = "/opt/witty/witty-server mcp codex";
    let off = |command: &str| Entry {
        enabled: false,
        ..Entry::new(command)
    };
    for command in [ours, "/old/witty-server mcp codex"] {
        let r = rig();
        r.has("codex", off(command));
        let told = r.turn_on_in_vain("codex");
        assert!(told.contains("switched off in Codex"), "{told}");
        assert_eq!(r.ran(), [CODEX_CHECK]);
        assert_eq!(r.entry("codex").unwrap(), command);
    }
    let r = rig();
    r.turn_on("codex");
    r.has("codex", off(ours));
    r.until("the reload", |r| r.answers.items()[0].reloaded);
    r.turn_off("codex");
    r.until("the removal", |r| r.entry("codex").is_none());
}
