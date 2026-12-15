//! The consent relay: held until the terminal is shown, and what an oversize request becomes.

use super::common::{ClientOptions, attach};
use super::support::{Harness, consent_needed, detach};
use jetty_agents::AgentCmd;
use jetty_core::{AdapterId, AgentEvent, ConsentChoiceCore};
use jetty_protocol::{AttachTo, ClientMsg, ConsentChoice};

#[test]
fn consent_request_held_until_terminal_shown() {
    let h = Harness::start(None, None);
    let (first, t) = attach(&h.server);
    let ws = first.workspace.as_ref().expect("workspace").id;
    detach(first);
    // At most one held per adapter: the latest.
    h.inject(consent_needed(t, "/home/me/.claude/old.json"));
    h.inject(consent_needed(t, "/home/me/.claude/settings.json"));

    let mut shown = h.server.connect_with(ClientOptions {
        attach: AttachTo::Workspace(ws),
        ..ClientOptions::default()
    });
    // Held requests go out in the attach's turn, before the `Synced`.
    shown.sync();
    assert_eq!(shown.consents.len(), 1, "{:?}", shown.consents);
    let req = &shown.consents[0];
    assert_eq!(req.adapter, "claude-code");
    assert_eq!(req.agent_name, "Claude Code");
    assert_eq!(req.path, "/home/me/.claude/settings.json");
    assert_eq!(req.addition, "{\"hooks\":{}}");

    // The answer reaches the host; an invalid adapter id is ignored.
    shown.send(&ClientMsg::Consent {
        adapter: jetty_protocol::WireText::cut("Not Valid"),
        choice: ConsentChoice::Add,
    });
    shown.send(&ClientMsg::Consent {
        adapter: jetty_protocol::WireText::cut("claude-code"),
        choice: ConsentChoice::NotNow,
    });
    let cmd = h.wait_cmd("a consent", |c| matches!(c, AgentCmd::Consent { .. }));
    assert_eq!(
        cmd,
        AgentCmd::Consent {
            adapter: AdapterId::new("claude-code").expect("adapter id"),
            choice: ConsentChoiceCore::NotNow,
        }
    );

    // While a window holds the terminal, a request goes straight to it.
    h.inject(consent_needed(t, "/home/me/.claude/again.json"));
    shown.wait_until("a second request", |c| c.consents.len() == 2);
    // A window attaching later gets nothing still held.
    let (mut later, _) = attach(&h.server);
    later.sync();
    assert_eq!(later.consents, []);
}

#[test]
fn oversize_consent_request_is_dropped() {
    let h = Harness::start(None, None);
    let (mut c, t) = attach(&h.server);
    let long = "/x".repeat(jetty_protocol::MAX_CONSENT_TEXT / 2 + 1);
    h.inject(consent_needed(t, &long));
    h.inject(consent_needed(t, "/home/me/.claude/settings.json"));
    // Both requests reached the router before the `Sync`.
    c.sync();
    let paths: Vec<&str> = c.consents.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(paths, ["/home/me/.claude/settings.json"]);
}

#[test]
fn an_over_long_consent_summary_is_cut_not_dropped() {
    let h = Harness::start(None, None);
    let (mut c, t) = attach(&h.server);
    let cap = jetty_protocol::MAX_CONSENT_SUMMARY;
    // A two-byte character straddles the cap: byte `cap - 1` starts it.
    let long = format!("{}é{}", "a".repeat(cap - 1), "b".repeat(100));
    let AgentEvent::ConsentNeeded {
        terminal,
        adapter,
        agent_name,
        mut integration,
    } = consent_needed(t, "/home/me/.claude/settings.json")
    else {
        unreachable!()
    };
    integration.summary = long.clone();
    h.inject(AgentEvent::ConsentNeeded {
        terminal,
        adapter,
        agent_name,
        integration,
    });
    c.wait_until("a request", |c| !c.consents.is_empty());
    let got = c.consents[0].summary.as_str();
    assert!(got.len() <= cap, "{} bytes", got.len());
    assert!(!got.is_empty() && long.starts_with(got));
}
