//! The consent relay: held until the terminal is shown, and what an oversize request becomes.

use super::common::{ClientOptions, attach};
use super::support::{Harness, consent_needed, detach, id};
use witty_agents::AgentCmd;
use witty_core::{AdapterId, AgentEvent, ConsentChoiceCore};
use witty_protocol::{AttachTo, ClientMsg, ConsentAbout, ConsentChoice};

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
    assert!(req.file_exists);

    // The answer reaches the host; an invalid adapter id is ignored.
    shown.send(&ClientMsg::Consent {
        adapter: witty_protocol::WireText::cut("Not Valid"),
        about: ConsentAbout::Activity,
        choice: ConsentChoice::Add,
    });
    shown.send(&ClientMsg::Consent {
        adapter: witty_protocol::WireText::cut("claude-code"),
        about: ConsentAbout::Activity,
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
    let long = "/x".repeat(witty_protocol::MAX_CONSENT_TEXT / 2 + 1);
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
    let cap = witty_protocol::MAX_CONSENT_SUMMARY;
    // A two-byte character straddles the cap: byte `cap - 1` starts it.
    let long = format!("{}é{}", "a".repeat(cap - 1), "b".repeat(100));
    let AgentEvent::ConsentNeeded {
        terminal,
        adapter,
        agent_name,
        mut integration,
        file_exists,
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
        file_exists,
    });
    c.wait_until("a request", |c| !c.consents.is_empty());
    let got = c.consents[0].summary.as_str();
    assert!(got.len() <= cap, "{} bytes", got.len());
    assert!(!got.is_empty() && long.starts_with(got));
}

/// #103: a window lost with the question open (its connection dropped, no `Detach`) answered nothing; the next window that shows
/// the terminal is asked again, and its answer reaches the host.
#[test]
fn a_question_a_lost_window_left_open_is_asked_again() {
    let h = Harness::start(None, None);
    let (mut lost, t) = attach(&h.server);
    let ws = lost.workspace.as_ref().expect("workspace").id;
    // A second window on its own workspace sees the list say when `ws` is no longer shown.
    let (mut watcher, _) = attach(&h.server);
    h.inject(consent_needed(t, "/home/me/.claude/settings.json"));
    lost.wait_until("the request", |c| c.consents.len() == 1);
    lost.disconnect();
    watcher.wait_until("the lost window's workspace detached", |c| {
        c.workspaces
            .as_ref()
            .is_some_and(|l| l.iter().any(|s| s.id == ws && !s.shown))
    });

    let mut again = h.server.connect_with(ClientOptions {
        attach: AttachTo::Workspace(ws),
        ..ClientOptions::default()
    });
    again.sync();
    assert_eq!(again.consents.len(), 1, "{:?}", again.consents);
    assert_eq!(again.consents[0].path, "/home/me/.claude/settings.json");
    again.send(&ClientMsg::Consent {
        adapter: witty_protocol::WireText::cut("claude-code"),
        about: ConsentAbout::Activity,
        choice: ConsentChoice::Add,
    });
    let cmd = h.wait_cmd("a consent", |c| matches!(c, AgentCmd::Consent { .. }));
    assert_eq!(
        cmd,
        AgentCmd::Consent {
            adapter: AdapterId::new("claude-code").expect("adapter id"),
            choice: ConsentChoiceCore::Add,
        }
    );
    watcher.sync();
    assert_eq!(watcher.consents, [], "the watcher never shows t");
}

/// #634: a question held for a terminal no window shows is dropped when the terminal exits, and the host is told
/// after the terminal's end, so it asks again the next time it detects the agent.
#[test]
fn a_question_held_for_an_exited_terminal_is_reported_dropped() {
    let h = Harness::start(None, None);
    let (first, t) = attach(&h.server);
    detach(first);
    h.inject(consent_needed(t, "/home/me/.claude/settings.json"));
    h.spawner
        .terminal(id(t))
        .expect("the attach's terminal")
        .exit(Some(0));
    h.wait_cmd("the terminal's end", |c| {
        *c == AgentCmd::TerminalEnded { terminal: id(t) }
    });
    let cmd = h.wait_cmd("the drop", |c| matches!(c, AgentCmd::ConsentDropped { .. }));
    assert_eq!(
        cmd,
        AgentCmd::ConsentDropped {
            adapter: AdapterId::new("claude-code").expect("adapter id"),
        }
    );
}
