use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use witty_agents::{AgentCmd, AgentHostConfig, AgentService, CLAUDE_CODE_ID};
use witty_core::{AdapterId, AgentSessionId};
use witty_core::{AgentEvent, ConsentState, ConsentStore};

use crate::support::*;

pub(crate) fn hook_line(terminal: u64, session_id: &str) -> String {
    format!(
        "{{\"terminal\":{terminal},\"event\":{{\"hook_event_name\":\"SessionStart\",\"session_id\":\"{session_id}\"}}}}\n"
    )
}

/// A status-app terminal 1; its first hook makes its monitor one started by hook.
pub(crate) fn hook_host(fx: &Fixture, socket: &Path, cfg: AgentHostConfig) -> Host {
    let h = fx.start_with(
        &MemStore::default(),
        Some(socket.to_path_buf()),
        procs("bash"),
        cfg,
    );
    h.send(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: None,
        profile_adapter: None,
    });
    h.send(AgentCmd::StatusApp {
        terminal: t(1),
        app: "claude-code".into(),
    });
    h.expect("Detected", |e| matches!(e, AgentEvent::Detected { .. }));
    h
}

#[test]
fn hook_socket_rejects_oversize_and_serves_peers_past_a_silent_one() {
    let fx = fixture();
    let socket = fx.dir.path().join("hooks.sock");
    // A line timeout far above anything the test waits: a host that served peers one at a time
    // would answer the second only after the silent peer timed out, so `WAIT` bounds nothing
    // tight and the silent peer must still be open when the second is served.
    let long = AgentHostConfig::new(
        Duration::from_millis(10),
        Duration::from_millis(20),
        Duration::from_secs(600),
    );
    let h = hook_host(&fx, &socket, long);
    let mut silent = UnixStream::connect(&socket).unwrap();

    let mut quick = UnixStream::connect(&socket).unwrap();
    quick.write_all(hook_line(1, "s-quick").as_bytes()).unwrap();
    drop(quick);
    // The first hook replaces the status-app monitor (its reset and detection come first).
    h.expect("the quick peer's session", |e| session(e, "s-quick"));
    // The silent peer was not timed out to serve it: still open, so a read would block.
    silent.set_nonblocking(true).unwrap();
    let mut buf = [0u8; 1];
    let read = silent.read(&mut buf);
    assert!(
        matches!(&read, Err(e) if e.kind() == io::ErrorKind::WouldBlock),
        "the silent peer should still be open: {read:?}"
    );

    // A line over 64 KiB is dropped, however valid.
    let pad = "x".repeat(65 * 1024);
    let oversize = format!(
        "{{\"terminal\":1,\"pad\":\"{pad}\",\"event\":{{\"hook_event_name\":\"SessionStart\",\"session_id\":\"s-big\"}}}}\n"
    );
    let mut big = UnixStream::connect(&socket).unwrap();
    let _ = big.write_all(oversize.as_bytes());
    drop(big);

    // After both: a valid line is the next session the host reports.
    let mut after = UnixStream::connect(&socket).unwrap();
    after.write_all(hook_line(1, "s-after").as_bytes()).unwrap();
    drop(after);
    let next = h.expect("next Session", |e| matches!(e, AgentEvent::Session { .. }));
    assert_eq!(
        next,
        AgentEvent::Session {
            terminal: t(1),
            session: AgentSessionId::new("s-after").unwrap(),
        }
    );
}

#[test]
fn hook_peer_slower_than_the_line_timeout_is_closed_and_ignored() {
    let fx = fixture();
    let socket = fx.dir.path().join("hooks.sock");
    let mut h = hook_host(&fx, &socket, SHORT);
    let mut slow = UnixStream::connect(&socket).unwrap();
    // The peer sends nothing until the host, past the line timeout, has closed the connection:
    // end of file or a reset, within WAIT, never a hang.
    slow.set_read_timeout(Some(WAIT)).unwrap();
    let mut buf = [0u8; 1];
    let closed = match slow.read(&mut buf) {
        Ok(n) => n == 0,
        Err(e) => !matches!(
            e.kind(),
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
        ),
    };
    assert!(
        closed,
        "the host did not close a silent peer within {WAIT:?}"
    );
    // A line sent after the close is never delivered.
    let _ = slow.write_all(hook_line(1, "s-late").as_bytes());
    let seen = h.barrier();
    assert!(
        !seen.iter().any(|e| session(e, "s-late")),
        "a late line was delivered: {seen:?}"
    );
}

#[test]
fn hook_for_an_unknown_terminal_is_ignored_and_host_drop_removes_socket() {
    let fx = fixture();
    let socket = fx.dir.path().join("hooks.sock");
    let mut h = fx.start(&MemStore::default(), Some(socket.clone()), procs("bash"));
    h.expect("Messaging", is_messaging);
    let mut s = UnixStream::connect(&socket).unwrap();
    s.write_all(hook_line(77, "s-x").as_bytes()).unwrap();
    drop(s);
    assert!(
        h.collect_for(Duration::from_millis(500)).is_empty(),
        "no monitor, no event"
    );
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");
    drop(h);
    assert!(!socket.exists(), "the hook socket goes with the host");
}

/// A hook line naming `adapter`, as the hook client sends since hook commands carry the id.
pub(crate) fn hook_line_for(adapter: &str, terminal: u64, session_id: &str) -> String {
    format!(
        "{{\"terminal\":{terminal},\"adapter\":\"{adapter}\",\"event\":{{\"hook_event_name\":\"SessionStart\",\"session_id\":\"{session_id}\"}}}}\n"
    )
}

/// As [`hook_line_for`], for a hook that the agent process `pid` ran.
pub(crate) fn hook_line_by(pid: u32, adapter: &str, terminal: u64, session_id: &str) -> String {
    let process = format!("\"process\":{{\"pid\":{pid},\"start_ticks\":1}},\"event\"");
    hook_line_for(adapter, terminal, session_id).replacen("\"event\"", &process, 1)
}

pub(crate) fn send_line(socket: &Path, line: &str) {
    let mut s = UnixStream::connect(socket).unwrap();
    s.write_all(line.as_bytes()).unwrap();
}

/// Sends `line` and waits for the server to close the connection, which it does after handing the
/// line to the host: the next line then reaches the host after this one.
pub(crate) fn send_line_and_wait(socket: &Path, line: &str) {
    let mut s = UnixStream::connect(socket).unwrap();
    s.write_all(line.as_bytes()).unwrap();
    let mut rest = Vec::new();
    s.read_to_end(&mut rest).unwrap();
}

/// The sessions reported until `last` arrives, and for a short while after it.
pub(crate) fn sessions_through(h: &Host, last: &str) -> Vec<String> {
    let name = |e: &AgentEvent| match e {
        AgentEvent::Session { session, .. } => Some(session.as_str().to_owned()),
        _ => None,
    };
    let mut seen: Vec<String> = Vec::new();
    while !seen.iter().any(|s| s == last) {
        seen.extend(name(&h.expect("Session", |e| name(e).is_some())));
    }
    seen.extend(
        h.collect_for(Duration::from_millis(200))
            .iter()
            .filter_map(name),
    );
    seen
}

#[test]
fn a_hook_for_another_adapter_is_dropped() {
    let fx = fixture();
    let socket = fx.dir.path().join("hooks.sock");
    let h = hook_host(&fx, &socket, SHORT);
    // Terminal 1 runs Claude Code's monitor: a line for another adapter, known or not, never
    // reaches it. Each foreign line is in the host before the accepted one is sent, so a delivered
    // foreign line is reported before `s-claude` and cannot slip past the check.
    send_line_and_wait(&socket, &hook_line_for("generic", 1, "s-generic"));
    send_line_and_wait(&socket, &hook_line_for("codex", 1, "s-codex"));
    send_line(&socket, &hook_line_for("claude-code", 1, "s-claude"));
    assert_eq!(sessions_through(&h, "s-claude"), ["s-claude"]);
}

/// A host started without a hook socket (an upgrade's new server, before the old one let go) serves hooks on one
/// given later, and refuses a second.
#[test]
fn a_hook_socket_given_later_is_served() {
    let fx = fixture();
    let socket = fx.dir.path().join("hooks.sock");
    let h = fx.start_with(&MemStore::default(), None, procs("bash"), SHORT);
    h.send(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: None,
        profile_adapter: None,
    });
    h.send(AgentCmd::StatusApp {
        terminal: t(1),
        app: "claude-code".into(),
    });
    h.expect("Detected", |e| matches!(e, AgentEvent::Detected { .. }));
    assert!(h.service.copy_hook_listener().is_none());
    assert!(
        h.service
            .listen_hooks(witty_platform::listen_at(&socket).unwrap())
    );
    let other = fx.dir.path().join("other.sock");
    assert!(
        !h.service
            .listen_hooks(witty_platform::listen_at(&other).unwrap()),
        "a second hook socket is refused"
    );
    send_line(&socket, &hook_line_for("claude-code", 1, "s-later"));
    assert_eq!(sessions_through(&h, "s-later"), ["s-later"]);
}

#[test]
fn a_hook_line_without_an_id_is_still_delivered() {
    let fx = fixture();
    let socket = fx.dir.path().join("hooks.sock");
    let h = hook_host(&fx, &socket, SHORT);
    // The line a hook client from a build before lines named their adapter sends (an older
    // `witty-server` at another path).
    send_line(&socket, &hook_line(1, "s-bare"));
    assert_eq!(sessions_through(&h, "s-bare"), ["s-bare"]);
}

/// A global hook installed before hook commands named their adapter: its entry is stale, so a
/// stored `Added` asks once more, and Add leaves one Witty entry per event, carrying the id.
#[test]
fn an_old_global_hook_asks_once_and_add_leaves_one_entry_per_event() {
    let fx = fixture();
    let store = MemStore::default();
    store
        .save(&[(AdapterId::new(CLAUDE_CODE_ID).unwrap(), ConsentState::Added)])
        .unwrap();
    let old = r#"sh -c '[ -n \"$WITTY_HOOK_SOCKET\" ] && [ -x \"/opt/witty/witty-server\" ] && exec \"/opt/witty/witty-server\" hook; exit 0' 'witty-server hook'"#;
    let entry = format!(r#"{{"hooks":[{{"type":"command","command":"{old}","async":true}}]}}"#);
    let tool = format!(
        r#"{{"matcher":"Bash","hooks":[{{"type":"command","command":"{old}","async":true}}]}}"#
    );
    let events = [
        ("SessionStart", &entry),
        ("SessionEnd", &entry),
        ("Notification", &entry),
        ("Stop", &entry),
        ("PreToolUse", &tool),
        ("PostToolUse", &tool),
        ("PostToolUseFailure", &tool),
    ];
    let hooks: Vec<String> = events
        .iter()
        .map(|(event, group)| format!(r#""{event}":[{group}]"#))
        .collect();
    fs::write(
        fx.settings(),
        format!(r#"{{"hooks":{{{}}}}}"#, hooks.join(",")),
    )
    .unwrap();

    let mut h = fx.start(&store, None, procs("claude"));
    h.ask_consent(1);
    h.claude_in(2);
    let seen = h.barrier();
    assert!(!seen.iter().any(is_consent_needed), "asked once: {seen:?}");
    h.send(add(AdapterId::new(CLAUDE_CODE_ID).unwrap()));
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");

    let written: serde_json::Value =
        serde_json::from_slice(&fs::read(fx.settings()).unwrap()).unwrap();
    for (event, _) in events {
        let commands: Vec<&str> = written["hooks"][event]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|g| g["hooks"].as_array().unwrap().iter())
            .filter_map(|h| h["command"].as_str())
            .collect();
        assert_eq!(commands.len(), 1, "{event}: {commands:?}");
        assert!(
            commands[0].contains("hook claude-code;"),
            "{event}: {}",
            commands[0]
        );
    }
}

/// Hooks reach the socket only from a local process: one for a terminal with no agent starts a
/// monitor, which takes it.
#[test]
fn a_hook_starts_a_monitor_for_a_terminal_without_one() {
    let fx = fixture();
    let socket = fx.dir.path().join("hooks.sock");
    let h = fx.start(&MemStore::default(), Some(socket.clone()), procs("bash"));
    h.claude_in(1);
    let mut s = UnixStream::connect(&socket).unwrap();
    s.write_all(hook_line(1, "s-h").as_bytes()).unwrap();
    drop(s);
    h.expect("Detected", |e| matches!(e, AgentEvent::Detected { .. }));
    h.expect("Session s-h", |e| session(e, "s-h"));
}

#[test]
fn a_named_hook_selects_its_adapter_even_after_claude_in_the_registry() {
    use std::sync::Arc;
    let fx = fixture();
    let socket = fx.dir.path().join("hooks.sock");
    let mut h = start_adapters(
        vec![
            Arc::new(fx.adapter()),
            Arc::new(witty_agents::AntigravityAdapter::new(None, vec![])),
            Arc::new(witty_agents::GenericAdapter::new()),
        ],
        &MemStore::default(),
        Some(socket.clone()),
        Box::new(procs("bash")),
        SHORT,
    );
    h.send(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: None,
        profile_adapter: None,
    });
    h.barrier();
    send_line(&socket, &hook_line_for("antigravity", 1, "ignored"));
    let detected = h.expect("Detected", |e| matches!(e, AgentEvent::Detected { .. }));
    assert!(matches!(detected,AgentEvent::Detected{adapter,..} if adapter.as_str()=="antigravity"));
}

#[test]
fn another_agents_hook_cannot_replace_a_matched_foreground() {
    use std::sync::Arc;
    let fx = fixture();
    let socket = fx.dir.path().join("hooks.sock");
    let mut h = start_adapters(
        vec![
            Arc::new(fx.adapter()),
            Arc::new(witty_agents::AntigravityAdapter::new(None, vec![])),
            Arc::new(witty_agents::GenericAdapter::new()),
        ],
        &MemStore::default(),
        Some(socket.clone()),
        Box::new(procs("agy")),
        SHORT,
    );
    // The synthetic Claude pid file must not identify this foreground.
    fs::remove_file(
        fx.config
            .join(format!("sessions/{}.json", std::process::id())),
    )
    .unwrap();
    h.claude_in(1);
    assert!(
        h.barrier().iter().any(
            |e| matches!(e,AgentEvent::Detected{adapter,..} if adapter.as_str()=="antigravity")
        )
    );
    send_line_and_wait(&socket, &hook_line_for("claude-code", 1, "foreign"));
    h.send(AgentCmd::StatusApp {
        terminal: t(1),
        app: "claude-code".into(),
    });
    let events = h.barrier();
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, AgentEvent::Detected { .. } | AgentEvent::Session { .. })),
        "{events:?}"
    );
}
