//! Agents in the router, end to end with a fake agent host: the terminal
//! environment, detection reaching tab titles and views, the activity feed
//! per window, the consent relay, messages between agents, launch plans, and the facts the router
//! reports to the host. On scripted terminals: what a terminal is started
//! with is read from its spawn spec, and its foreground program is set on its
//! script.
#![allow(clippy::expect_used, clippy::match_wild_err_arm)]
// Tests fill wire structs from `Default` and set the fields a case needs.
#![allow(clippy::field_reassign_with_default)]

#[path = "../common/mod.rs"]
mod common;
mod consent;
mod messages;
mod support;

use std::time::Instant;

use common::{
    ClientOptions, LIVENESS, PROGRAM, active_terms, attach, flush, leaves, script, spec_of,
};
use support::{Harness, activity_for, detach, env_value, finished, id, key, started};
use witty_agents::AgentCmd;
use witty_core::{
    ActivityEvent, AdapterId, AgentEvent, AgentSessionId, CommandOutcome, LaunchPlan,
};
use witty_protocol::{AttachTo, ClientMsg, EntryStateView, LaunchPlace, LaunchSpec, TerminalId};

#[test]
fn terminal_env_has_id_and_hook_socket() {
    let h = Harness::start(None, Some("/run/witty-test/hooks.sock"));
    // A profile's environment cannot override them.
    let mut launch = LaunchSpec::default();
    launch.env = common::env_pairs(&[
        ("WITTY_TERMINAL_ID", "bogus"),
        ("WITTY_HOOK_SOCKET", "/elsewhere"),
    ]);
    let mut c = h.server.connect_with(ClientOptions {
        launch: Some(launch),
        ..ClientOptions::default()
    });
    let t = active_terms(&c.wait_workspace(|w| !w.tabs.is_empty()))[0];
    let spec = spec_of(&h.spawner, t);
    assert_eq!(env_value(&spec, "WITTY_TERMINAL_ID"), Some(t.to_string()));
    assert_eq!(
        env_value(&spec, "WITTY_HOOK_SOCKET").as_deref(),
        Some("/run/witty-test/hooks.sock")
    );

    // Without a hook socket the variable is set empty, so one in the
    // server's own environment (a server started inside a Witty terminal)
    // does not reach the terminal.
    let h = Harness::start(None, None);
    let mut launch = LaunchSpec::default();
    launch.env = common::env_pairs(&[("WITTY_HOOK_SOCKET", "/elsewhere")]);
    let mut c = h.server.connect_with(ClientOptions {
        launch: Some(launch),
        ..ClientOptions::default()
    });
    let t = active_terms(&c.wait_workspace(|w| !w.tabs.is_empty()))[0];
    let spec = spec_of(&h.spawner, t);
    assert_eq!(env_value(&spec, "WITTY_TERMINAL_ID"), Some(t.to_string()));
    assert_eq!(env_value(&spec, "WITTY_HOOK_SOCKET").as_deref(), Some(""));
}

#[test]
fn detected_agent_names_tab_and_reaches_view() {
    let h = Harness::start(None, None);
    let (mut c, t) = attach(&h.server);
    h.inject(AgentEvent::Detected {
        terminal: id(t),
        adapter: AdapterId::new("claude-code").expect("adapter id"),
        name: "Claude Code".into(),
        icon: Some([[1, 2, 3, 4]; 8]),
    });
    let v = c.wait_workspace(|w| w.terminals[0].agent.is_some());
    // The display name is for the UI, never the tab.
    assert_ne!(v.tabs[0].title, "Claude Code");
    let agent = v.terminals[0].agent.clone().expect("agent view");
    assert_eq!(agent.adapter, "claude-code");
    assert_eq!(agent.name, "Claude Code");
    assert_eq!(agent.icon, Some([[1, 2, 3, 4]; 8]));
    assert_eq!((agent.title, agent.session_id), (None, None));

    h.inject(AgentEvent::Title {
        terminal: id(t),
        title: "fix the build".into(),
    });
    h.inject(AgentEvent::Session {
        terminal: id(t),
        session: AgentSessionId::new("s-1").expect("session id"),
    });
    let v = c.wait_workspace(|w| {
        w.terminals[0]
            .agent
            .as_ref()
            .is_some_and(|a| a.session_id.as_deref() == Some("s-1"))
    });
    assert_eq!(v.tabs[0].title, "fix the build");
    assert_eq!(
        v.terminals[0]
            .agent
            .as_ref()
            .and_then(|a| a.title.as_deref()),
        Some("fix the build")
    );

    h.inject(AgentEvent::Ended { terminal: id(t) });
    let v = c.wait_workspace(|w| w.terminals[0].agent.is_none());
    assert_ne!(v.tabs[0].title, "fix the build");
}

#[test]
fn activity_snapshot_on_attach_then_upserts() {
    let h = Harness::start(None, None);
    let (a, t) = attach(&h.server);
    let ws = a.workspace.as_ref().expect("workspace").id;
    detach(a);
    h.inject(started(t, "k1", "make"));
    h.inject(finished(t, "k1", "ok\n"));
    h.inject(started(t, "k2", "cargo test"));

    let mut b = h.server.connect_with(ClientOptions {
        attach: AttachTo::Workspace(ws),
        ..ClientOptions::default()
    });
    b.wait_until("the activity snapshot", |c| {
        c.activity
            .iter()
            .any(|(term, reset, _)| *term == t && *reset)
    });
    let (_, _, entries) = b
        .activity
        .iter()
        .find(|(term, reset, _)| *term == t && *reset)
        .expect("snapshot")
        .clone();
    let commands: Vec<&str> = entries.iter().map(|e| e.command.as_str()).collect();
    assert_eq!(commands, ["make", "cargo test"]);
    assert_eq!(entries[0].state, EntryStateView::Passed);
    assert_eq!(entries[0].output_bytes, 3);
    assert_eq!(entries[0].duration_ms, Some(500));
    assert_eq!(entries[1].state, EntryStateView::Running);

    let from = b.activity.len();
    h.inject(finished(t, "k2", "done"));
    b.wait_until("an upsert", |c| !activity_for(c, t, from).is_empty());
    assert_eq!(
        activity_for(&b, t, from),
        [(false, vec![EntryStateView::Passed])]
    );
    let (_, _, upsert) = b.activity.last().expect("upsert");
    assert_eq!(upsert[0].id, entries[1].id, "replaces the running entry");
}

/// One host event carrying more activity than a client's queue holds
/// messages (4096) reaches the window as one `Activity` with the changed
/// entries the log kept, and the window stays connected.
#[test]
fn a_long_replay_reaches_the_window_as_one_message() {
    let h = Harness::start(None, None);
    let (mut c, t) = attach(&h.server);
    c.sync();
    let from = c.activity.len();
    let events = (0..5000)
        .map(|n| ActivityEvent::CommandStarted {
            key: key(&format!("k{n}")),
            command: format!("echo {n}"),
            at_unix_ms: Some(1_000),
        })
        .collect();
    h.inject(AgentEvent::Activity {
        terminal: id(t),
        events,
    });
    // The same key again in one batch: one entry, in its latest state.
    h.inject(AgentEvent::Activity {
        terminal: id(t),
        events: vec![
            ActivityEvent::CommandStarted {
                key: key("again"),
                command: "make".into(),
                at_unix_ms: Some(1_000),
            },
            ActivityEvent::CommandFinished {
                key: key("again"),
                outcome: CommandOutcome::Passed,
                output: String::new(),
                at_unix_ms: Some(1_500),
            },
        ],
    });
    // Both batches reached the router before the `Sync`.
    c.sync();
    let got = activity_for(&c, t, from);
    assert_eq!(got.len(), 2, "one message per batch");
    assert_eq!(got[0].1.len(), 500, "the entries the log kept");
    assert_eq!(got[1], (false, vec![EntryStateView::Passed]));

    // Still connected: a later event arrives.
    h.inject(started(t, "later", "ls"));
    c.wait_until("a later upsert", |c| activity_for(c, t, from).len() == 3);
}

#[test]
fn activity_output_only_for_owned_terminals() {
    let h = Harness::start(None, None);
    let (mut a, ta) = attach(&h.server);
    let (mut b, tb) = attach(&h.server);
    h.inject(started(ta, "k1", "ls"));
    h.inject(finished(ta, "k1", "hello-out"));
    a.wait_until("the finished entry", |c| {
        activity_for(c, ta, 0).contains(&(false, vec![EntryStateView::Passed]))
    });
    assert_eq!(activity_for(&b, ta, 0), [], "b holds no {ta}");
    let entry = a.activity.last().expect("entry").2[0].id;

    a.send(&ClientMsg::ActivityOutput {
        term: TerminalId::from(ta),
        entry,
    });
    a.wait_until("the output", |c| !c.activity_outputs.is_empty());
    assert_eq!(a.activity_outputs, [(ta, entry, "hello-out".into(), false)]);

    // Not b's terminal: no answer. b's own (with no such entry) is answered
    // empty, after the first had its chance.
    b.send(&ClientMsg::ActivityOutput {
        term: TerminalId::from(ta),
        entry,
    });
    b.send(&ClientMsg::ActivityOutput {
        term: TerminalId::from(tb),
        entry,
    });
    b.wait_until("an answer", |c| !c.activity_outputs.is_empty());
    // The router answers in order: once the span's answer is here, a second
    // output answer would have been too.
    flush(&mut b);
    assert_eq!(b.activity_outputs, [(tb, entry, String::new(), false)]);
}

#[test]
fn activity_snapshot_follows_a_moved_tab() {
    let h = Harness::start(None, None);
    let (mut a, _) = attach(&h.server);
    a.send(&ClientMsg::NewTab { cwd_from: None });
    let view = a.wait_workspace(|w| w.tabs.len() == 2);
    let (m, tab) = (leaves(&view.tabs[1])[0], view.tabs[1].id);
    let (mut b, _) = attach(&h.server);
    h.inject(started(m, "k1", "make"));
    a.wait_until("a's upsert", |c| {
        activity_for(c, m, 0).contains(&(false, vec![EntryStateView::Running]))
    });

    a.send(&ClientMsg::DropTabOutside { tab });
    b.wait_until("the offer", |c| c.offers.contains(&tab.0));
    let from_b = b.activity.len();
    b.send(&ClientMsg::ClaimDroppedTab { tab, index: None });
    b.wait_until("b's snapshot", |c| !activity_for(c, m, from_b).is_empty());
    assert_eq!(
        activity_for(&b, m, from_b),
        [(true, vec![EntryStateView::Running])]
    );
    a.wait_workspace(|w| w.tabs.len() == 1);

    let (from_a, from_b) = (a.activity.len(), b.activity.len());
    h.inject(finished(m, "k1", "ok"));
    b.wait_until("b's upsert", |c| !activity_for(c, m, from_b).is_empty());
    assert_eq!(
        activity_for(&b, m, from_b),
        [(false, vec![EntryStateView::Passed])]
    );
    // The event reached the router before a's `Sync`.
    a.sync();
    assert!(
        activity_for(&a, m, from_a).is_empty(),
        "a no longer holds it"
    );
}

#[test]
fn only_direct_interactive_codex_profiles_get_the_graphics_hint() {
    use std::sync::Arc;
    use witty_agents::{
        AgentHost, AgentHostConfig, CodexAdapter, GenericAdapter, HostMessaging, SystemProcesses,
    };

    let state = tempfile::tempdir().expect("state");
    let (server, spawner) = common::TestServer::scripted_with(|cfg| {
        cfg.agents = AgentHost::start(
            vec![
                Arc::new(CodexAdapter::new(None)),
                Arc::new(GenericAdapter::new()),
            ],
            Box::new(witty_persist::JsonConsentStore::new(state.path())),
            None,
            Arc::new(cfg.inbox.agent_events()),
            Box::new(SystemProcesses::default()),
            AgentHostConfig::default(),
            HostMessaging::off(),
        )
        .expect("agent host");
    });
    let (mut client, shell) = attach(&server);
    assert_eq!(env_value(&spec_of(&spawner, shell), "TERM_PROGRAM"), None);
    let cases: &[(Option<&str>, &[&str], bool)] = &[
        (Some("codex"), &["codex"], true),
        (
            Some("codex"),
            &["/opt/my apps/codex", "-m", "demo", "don't run $x"],
            true,
        ),
        (Some("codex"), &["codex", "resume", "--last"], true),
        (Some("codex"), &["codex", "exec", "task"], false),
        (Some("codex"), &["codex", "--remote=example"], false),
        (Some("codex"), &["sh", "-c", "codex"], false),
        (
            Some("codex"),
            &["env", "TERM_PROGRAM=custom", "codex"],
            false,
        ),
        (Some("codex"), &["x=y/codex", "sh"], false),
        (Some("generic"), &["codex"], false),
        (None, &["codex"], false),
    ];
    for (index, &(agent, argv, hint)) in cases.iter().enumerate() {
        let mut spec = LaunchSpec::default();
        spec.command = common::args(argv);
        spec.agent = agent.map(witty_protocol::WireText::cut);
        client.send(&ClientMsg::Launch {
            spec,
            place: LaunchPlace::NewTab,
        });
        let view = client.wait_workspace(|ws| ws.tabs.len() == index + 2);
        let launched = spec_of(&spawner, active_terms(&view)[0]);
        let mut expected = Vec::new();
        if hint {
            expected.extend(["/usr/bin/env", "TERM_PROGRAM=witty+kitty"]);
        }
        expected.extend_from_slice(argv);
        assert_eq!(launched.shell[5..], expected, "{agent:?} {argv:?}");
        assert_eq!(env_value(&launched, "TERM_PROGRAM"), None);
    }
}

#[test]
fn profile_launch_gets_hook_settings() {
    let settings = "{\"hooks\":{}}".to_owned();
    let plan = LaunchPlan {
        args: vec!["--settings".into(), settings.clone()],
        env: vec![("PLAN_VAR".into(), "1".into())],
    };
    let h = Harness::start(Some(plan), None);
    let (c, t) = attach(&h.server);
    let shell = spec_of(&h.spawner, t);
    let cmd = h.wait_cmd(
        "the shell's start",
        |c| matches!(c, AgentCmd::TerminalStarted { terminal, .. } if *terminal == id(t)),
    );
    assert!(
        matches!(
            cmd,
            AgentCmd::TerminalStarted {
                profile_adapter: None,
                ..
            }
        ),
        "{cmd:?}"
    );

    let mut spec = LaunchSpec::default();
    spec.profile = witty_protocol::WireName::cut("Claude Code here");
    spec.command = common::args(&["true"]);
    spec.agent = Some(witty_protocol::WireText::cut("claude-code"));
    spec.env = common::env_pairs(&[("WITTY_TERMINAL_ID", "bogus")]);
    c.send(&ClientMsg::Launch {
        spec,
        place: LaunchPlace::NewTab,
    });
    let (adapter, req) = h.plans.recv_timeout(LIVENESS).expect("a launch plan");
    assert_eq!(adapter, AdapterId::new("claude-code").expect("adapter id"));
    assert_eq!(req.argv, ["true"]);
    assert!(h.plans.try_recv().is_err(), "the shell launch got no plan");

    // The plan is asked for before the terminal starts.
    common::poll_until("the launch's terminal started", || {
        h.spawner.terminal(req.terminal).is_some()
    });
    let launched = spec_of(&h.spawner, req.terminal.get());
    let want: Vec<String> = ["-l", "-c", "exec \"$@\"", "witty", "true", "--settings"]
        .into_iter()
        .map(str::to_owned)
        .chain([settings])
        .collect();
    assert_eq!(launched.shell[0], shell.shell[0]);
    assert_eq!(
        launched.shell[1..],
        want[..],
        "args before the login-shell wrap"
    );
    let env = |k: &str| {
        launched
            .env
            .iter()
            .rposition(|(n, _)| n == k)
            .map(|i| (i, launched.env[i].1.clone()))
    };
    let (plan_at, _) = env("PLAN_VAR").expect("the plan's environment");
    let (id_at, value) = env("WITTY_TERMINAL_ID").expect("the terminal id");
    assert_eq!(
        value,
        req.terminal.get().to_string(),
        "the router's id wins"
    );
    assert!(plan_at < id_at);

    let cmd = h.wait_cmd(
        "the launch's start",
        |c| matches!(c, AgentCmd::TerminalStarted { terminal, .. } if *terminal == req.terminal),
    );
    assert!(
        matches!(
            &cmd,
            AgentCmd::TerminalStarted { profile_adapter: Some(a), .. } if *a == AdapterId::new("claude-code").expect("adapter id")
        ),
        "{cmd:?}"
    );
    // `true` exits at once.
    h.spawner
        .terminal(req.terminal)
        .expect("the launch's terminal")
        .exit(Some(0));
    h.wait_cmd("the launch's end", |c| {
        *c == AgentCmd::TerminalEnded {
            terminal: req.terminal,
        }
    });
}

#[test]
fn foreground_change_is_reported_to_agents() {
    let h = Harness::start(None, None);
    let (_c, t) = attach(&h.server);
    // The host is told whether the leader is the shell: it looks for an agent only in a program.
    let is_fg = |c: &AgentCmd, want: &dyn Fn(u32, bool) -> bool| matches!(c, AgentCmd::Foreground { terminal, pid: Some(p), shell: is_shell } if *terminal == id(t) && want(*p, *is_shell));
    let first = h.wait_cmd("the shell in the foreground", |c| is_fg(c, &|_, sh| sh));
    let AgentCmd::Foreground {
        pid: Some(shell), ..
    } = first
    else {
        unreachable!("matched a foreground report")
    };
    script(&h.spawner, t).set_foreground(Some(PROGRAM));
    h.wait_cmd("a program in the foreground", |c| {
        is_fg(c, &|p, sh| p == PROGRAM && !sh)
    });
    script(&h.spawner, t).set_foreground(Some(shell));
    h.wait_cmd("the shell back", |c| is_fg(c, &|p, sh| p == shell && sh));
    // A program that replaced the shell (`exec`) keeps its pid: the host is told it is no shell.
    let program = script(&h.spawner, t);
    program.set_replaced(true);
    program.output(b"\x1b]133;C\x07");
    h.wait_cmd("a program in the shell's place", |c| {
        is_fg(c, &|p, sh| p == shell && !sh)
    });
}

#[test]
fn status_app_is_reported_to_agents() {
    let h = Harness::start(None, None);
    let (_c, t) = attach(&h.server);
    script(&h.spawner, t).output(b"\x1b]7501;state=done:app=demo\x1b\\");
    h.wait_cmd("the app", |c| {
        *c == AgentCmd::StatusApp {
            terminal: id(t),
            app: "demo".into(),
        }
    });
    script(&h.spawner, t).output(b"\x1b]7501;state=clear\x1b\\");
    h.wait_cmd("no app", |c| {
        *c == AgentCmd::StatusApp {
            terminal: id(t),
            app: String::new(),
        }
    });
}

#[test]
fn closing_a_terminal_tells_the_host_at_once_and_only_once() {
    let h = Harness::start(None, None);
    let (mut c, _) = attach(&h.server);
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let view = c.wait_workspace(|w| w.tabs.len() == 2);
    let t = leaves(&view.tabs[1])[0];
    // The program ignores the hangup: the terminal ends only when the test
    // says so, well after the close.
    let program = script(&h.spawner, t);
    program.hold_kill();
    // Only what follows the close counts.
    c.sync();
    let _ = h.take_cmds();
    c.send(&ClientMsg::CloseTerminal {
        term: TerminalId::from(t),
    });
    c.send(&ClientMsg::NewTab { cwd_from: None });
    // The router handles the close before the new tab: the host hears the
    // end before the next start, not after the delayed exit.
    let mut seen = Vec::new();
    let deadline = Instant::now() + LIVENESS;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let cmd = h
            .cmds
            .recv_timeout(left)
            .expect("the next terminal's start");
        let next = matches!(&cmd, AgentCmd::TerminalStarted { .. });
        seen.push(cmd);
        if next {
            break;
        }
    }
    assert!(
        seen.contains(&AgentCmd::TerminalEnded { terminal: id(t) }),
        "TerminalEnded before the next start: {seen:?}"
    );
    assert!(program.kills() > 0, "the close did not end the terminal");

    // The delayed exit tells it nothing more: the exit reached the router
    // before the `Sync`, and the host is told on the router's thread.
    program.exit(None);
    c.sync();
    let after = h.take_cmds();
    assert!(
        !after.contains(&AgentCmd::TerminalEnded { terminal: id(t) }),
        "told twice: {after:?}"
    );
}
