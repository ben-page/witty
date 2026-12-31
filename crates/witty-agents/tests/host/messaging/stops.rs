//! Changes that are interrupted: by the user, by the end of the host, and by an upgrade.

use std::fs;

use witty_core::{ConsentChoiceCore, ConsentState};

use super::rig::*;
use crate::support::*;

/// The user's settings, with a rule of their own that is also one of Witty's.
const USERS_RULE: &str =
    "{\n  \"permissions\": {\n    \"allow\": [\n      \"mcp__witty__list_agents\"\n    ]\n  }\n}\n";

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
