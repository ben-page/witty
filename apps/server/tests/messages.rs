//! Messages between agents end to end (ADR-0022): a real server, and agents that are shell scripts named `claude`,
//! which start the real `witty-server mcp` and `witty-server hook --wait` as Claude Code does. No agent program runs.
//!
//! Sandboxed (see `support`), and without the variables of a Witty or an agent that the tests themselves run in.
#![allow(clippy::expect_used)]

mod support;

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;

use support::keeper::{LIVENESS, Window, leaves, poll, poll_within, use_sh};
use support::{Stray, copy_program, runtime_dir, server_command, turn_messages_on, write_program};
use witty_core::MESSAGE_NOTICE;
use witty_platform::{accept, connect_at, listen_at, peer_pid};
use witty_protocol::{ClientMsg, TerminalId};

const SERVER: &str = env!("CARGO_BIN_EXE_witty-server");

/// A process this test started, killed and reaped on drop.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Takes the variables of the Witty and the agent around the tests out of `cmd`.
fn clean(cmd: &mut Command) {
    for (name, _) in std::env::vars_os() {
        let text = name.to_string_lossy();
        let theirs = ["WITTY_", "CLAUDE", "CODEX"];
        if theirs.iter().any(|t| text.starts_with(t)) && text != "WITTY_TRAY" {
            cmd.env_remove(&name);
        }
    }
}

/// Writes the script `<dir>/<name>`, which runs `body`.
fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    write_program(&path, &format!("#!/bin/sh\n{body}"));
    path
}

fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// An agent in a terminal: its folder, and the end of its MCP server's stdin that the test writes.
struct Agent {
    dir: PathBuf,
    input: Option<File>,
    calls: u32,
}

impl Agent {
    /// Has the shell in `term` run the agent `program`, in the folder `<tmp>/<name>`.
    fn start(window: &Window, term: TerminalId, program: &Path, tmp: &Path, name: &str) -> Self {
        let dir = tmp.join(name);
        std::fs::create_dir(&dir).expect("the agent's folder");
        let line = format!("'{}' '{}'\r", program.display(), dir.display());
        window.type_text(term, &line);
        poll("the agent runs", || {
            dir.join("ready").exists().then_some(())
        });
        let input = File::options().write(true).open(dir.join("in"));
        let mut agent = Self {
            dir,
            input: Some(input.expect("open the MCP server's stdin")),
            calls: 0,
        };
        agent.send(
            r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{}}}"#,
        );
        assert_eq!(agent.answer(0)["protocolVersion"], "2025-11-25");
        agent
    }

    fn send(&mut self, line: &str) {
        let input = self.input.as_mut().expect("stdin is open");
        writeln!(input, "{line}").expect("write to the MCP server");
    }

    /// The result of request `id`, once its line is on the MCP server's stdout, which holds nothing but JSON lines.
    fn answer(&self, id: u32) -> serde_json::Value {
        // A call can be sent again for 5 seconds.
        poll_within("an answer", LIVENESS * 2, || {
            let out = std::fs::read_to_string(self.dir.join("out")).ok()?;
            let (whole, _) = out.rsplit_once('\n')?;
            let line = whole.lines().map(json).find(|l| l["id"] == id)?;
            Some(line["result"].clone())
        })
    }

    /// Calls `tool`, and returns its text and whether it is an error.
    fn call(&mut self, tool: &str, arguments: &serde_json::Value) -> (String, bool) {
        self.calls += 1;
        let id = self.calls;
        self.send(
            &serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": tool, "arguments": arguments}})
            .to_string(),
        );
        let result = self.answer(id);
        let text = result["content"][0]["text"].as_str().expect("text");
        (text.to_owned(), result["isError"] == true)
    }

    /// [`call`](Self::call), which must succeed, and the rows of its result.
    fn rows(&mut self, tool: &str) -> Vec<serde_json::Value> {
        let (text, is_error) = self.call(tool, &serde_json::json!({}));
        assert!(!is_error, "{text}");
        text.lines()
            .filter(|l| l.starts_with('{'))
            .map(json)
            .collect()
    }

    /// Waits until the agent's waiting hook has ended: its exit code, and what it gave the agent.
    fn woken(&self) -> (String, String) {
        let read = |name| std::fs::read_to_string(self.dir.join(name)).expect("read");
        poll_within("the waiting hook ends", LIVENESS * 2, || {
            self.dir.join("waited").exists().then_some(())
        });
        (read("waited").trim().to_owned(), read("notice"))
    }
}

/// The whole exchange: A sends, B's hook wakes it, B reads and replies, A's hook wakes it, and A reads the reply.
#[test]
fn two_agents_exchange_messages() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let tmp = tmp.path();
    let runtime = runtime_dir(tmp, "run");
    use_sh(tmp);
    turn_messages_on(tmp);
    let program = script(
        tmp,
        "claude",
        &format!(
            "cd \"$1\" || exit 1\n\
             mkfifo in\n\
             '{SERVER}' mcp claude-code < in > out 2> mcp-errors &\n\
             : > ready\n\
             echo '{{}}' | '{SERVER}' hook claude-code --wait > printed 2> notice\n\
             echo $? > code && mv code waited\n\
             wait $!\n\
             echo $? > code && mv code ended\n"
        ),
    );
    let mut cmd = server_command(tmp, &runtime);
    clean(&mut cmd);
    let server = cmd.arg("--foreground").stderr(Stdio::null()).spawn();
    let _server = Started(server.expect("start witty-server"));
    let socket = runtime.join("witty").join("server.sock");
    let stream = poll("the server answers", || connect_at(&socket).ok());
    let mut window = Window::attach(stream);
    let first = leaves(&window.workspace(|w| !w.tabs.is_empty()), 0)[0];
    window.send(&ClientMsg::NewTab { cwd_from: None });
    let second = leaves(&window.workspace(|w| w.tabs.len() == 2), 1)[0];

    let mut a = Agent::start(&window, first, &program, tmp, "a");
    let mut b = Agent::start(&window, second, &program, tmp, "b");
    let id = poll("A sees B", || {
        let rows = a.rows("list_agents");
        let row = rows.first()?;
        assert_eq!((&row["agent"], rows.len()), (&json("\"Claude Code\""), 1));
        assert_eq!(row["can_receive"], true, "{row}");
        Some(row["id"].clone())
    });

    let question = "How much space does the banner need clear?";
    let message = serde_json::json!({"to": id, "text": question});
    let (text, is_error) = a.call("send_message", &message);
    assert!(!is_error, "{text}");
    let woken = ("2".to_owned(), format!("{MESSAGE_NOTICE}\n"));
    assert_eq!(b.woken(), woken);
    let got = b.rows("read_messages");
    assert_eq!(got.len(), 1);
    assert_eq!(
        (&got[0]["text"], &got[0]["from_user"]),
        (&question.into(), &false.into())
    );
    assert!(
        !a.dir.join("waited").exists(),
        "A was woken by its own message"
    );

    let reply = serde_json::json!({"message_id": got[0]["id"], "text": "40 units."});
    let (text, is_error) = b.call("reply_to_message", &reply);
    assert!(!is_error, "{text}");
    assert_eq!(a.woken(), woken);
    let got = a.rows("read_messages");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0]["text"], "40 units.");
    assert_eq!(a.rows("read_messages"), Vec::<serde_json::Value>::new());

    for mut agent in [a, b] {
        agent.input = None;
        // The script waits for its MCP server.
        poll("the MCP server ends with its stdin", || {
            agent.dir.join("ended").exists().then_some(())
        });
        for (file, content) in [("ended", "0\n"), ("mcp-errors", ""), ("printed", "")] {
            let got = std::fs::read_to_string(agent.dir.join(file)).expect("read");
            assert_eq!(got, content, "{file}");
        }
    }
}

/// A child that another test forks has this process's files open until it execs. Here that takes a while, for each looks
/// for its program in many folders first.
#[test]
fn a_program_just_made_starts_while_other_tests_fork() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let long_path = "/n:".repeat(40_000) + "/usr/bin:/bin";
    // Gone when the test ends, and the threads with it.
    let running = Arc::new(());
    for _ in 0..4 {
        let (running, path) = (Arc::downgrade(&running), long_path.clone());
        std::thread::spawn(move || {
            while running.strong_count() > 0 {
                let forked = Command::new("true").env("PATH", &path).status();
                assert!(forked.expect("run true").success());
            }
        });
    }
    let mut refused = Vec::new();
    for i in 0..50 {
        let copy = tmp.path().join(format!("copy-{i}"));
        copy_program(Path::new("/bin/sh"), &copy);
        for program in [script(tmp.path(), &format!("script-{i}"), "exit 0\n"), copy] {
            let started = Command::new(&program).args(["-c", "exit 0"]).status();
            refused.extend(started.err().map(|e| format!("{}: {e}", program.display())));
            std::fs::remove_file(&program).expect("remove the program");
        }
    }
    assert_eq!(refused, Vec::<String>::new());
}

/// `witty-server` with `args` in a sandbox at `tmp`.
fn client(tmp: &Path, args: &[&str]) -> Command {
    let mut cmd = server_command(tmp, &tmp.join("run"));
    clean(&mut cmd);
    cmd.args(args);
    cmd
}

fn run(mut cmd: Command) -> Output {
    cmd.stdout(Stdio::piped())
        .output()
        .expect("run witty-server")
}

/// Kills an agent whose waiting hook has `stdin`, run by the script line `hook`, and checks that the hook ends.
fn a_hook_ends_with_its_agent(stdin: &str, hook: &str) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let tmp = tmp.path();
    // A server that keeps the waiter and never answers.
    let listener = listen_at(&tmp.join("control.sock")).expect("listen");
    let program = script(
        tmp,
        "claude",
        &format!(
            "cd '{}'\nmkfifo pipe\nexec 3<> pipe\n({hook}) < {stdin} &\nwait\n",
            tmp.display()
        ),
    );
    let mut cmd = Command::new(program);
    clean(&mut cmd);
    cmd.env("WITTY_HOOK_SOCKET", tmp.join("hooks.sock"))
        .env("WITTY_TERMINAL_ID", "7")
        .stdin(Stdio::null());
    let mut agent = Started(cmd.spawn().expect("start the agent"));
    let connection = accept(&listener).expect("the waiter connects");
    let mut lines = BufReader::new(&connection);
    let mut request = String::new();
    lines.read_line(&mut request).expect("a request");
    assert_eq!(json(&request)["op"], "wait");
    let waiter = peer_pid(&connection).expect("the waiter's pid");
    let waiter = Stray::open(waiter, "witty-server").expect("the waiter runs");
    agent.0.kill().expect("kill the agent");
    agent.0.wait().expect("reap the agent");
    assert!(
        waiter.exits_within(LIVENESS),
        "the waiter outlived its agent"
    );
    assert_eq!(lines.read(&mut [0; 1]).expect("the end"), 0);
}

/// The hook's stdin cannot tell it: here the pipe stays open, for the hook itself inherits the end that writes.
#[test]
fn a_waiting_hook_ends_with_its_agent_though_its_stdin_stays_open() {
    a_hook_ends_with_its_agent("pipe", &format!("exec '{SERVER}' hook claude-code --wait"));
}

#[test]
fn a_waiting_hook_ends_with_its_agent_after_its_stdin_closed() {
    let hook = format!("exec '{SERVER}' hook claude-code --wait");
    a_hook_ends_with_its_agent("/dev/null", &hook);
}

/// The hook's shell outlives the agent, because it waits for the hook.
#[test]
fn a_waiting_hook_ends_with_its_agent_and_not_with_a_shell_between() {
    let hook = format!("sh -c '\"{SERVER}\" hook claude-code --wait; true'");
    a_hook_ends_with_its_agent("/dev/null", &hook);
}

#[test]
fn a_waiting_hook_outside_witty_ends_at_once_and_says_nothing() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let out = run(client(tmp.path(), &["hook", "claude-code", "--wait"]));
    assert_eq!(out.status.code(), Some(0));
    assert_eq!((out.stdout, out.stderr), (Vec::new(), Vec::new()));
}

/// The test is the agent here. Its hooks run through a shell, as Codex runs them.
#[test]
fn a_hook_names_the_process_that_ran_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let socket = tmp.path().join("hooks.sock");
    let listener = listen_at(&socket).expect("hook socket");
    let mut hook = Command::new("sh");
    clean(&mut hook);
    let mut hook = hook
        .args(["-c", &format!("'{SERVER}' hook codex; true")])
        .env("WITTY_TERMINAL_ID", "5")
        .env("WITTY_HOOK_SOCKET", &socket)
        .stdin(Stdio::piped())
        .spawn()
        .map(Started)
        .expect("run the hook");
    let event =
        r#"{"hook_event_name":"SessionStart","session_id":"bbbb0002-bbbb-4bbb-8bbb-000000000002"}"#;
    let mut stdin = hook.0.stdin.take().expect("stdin");
    stdin.write_all(event.as_bytes()).expect("the event");
    drop(stdin);
    let mut line = String::new();
    let stream = accept(&listener).expect("the hook connects");
    BufReader::new(&stream).read_line(&mut line).expect("line");
    let line = json(&line);
    assert_eq!(line["terminal"], 5);
    assert_eq!(line["process"]["pid"], std::process::id(), "{line}");
    assert!(line["process"]["start_ticks"].is_u64(), "{line}");
}

#[test]
fn an_mcp_server_for_an_unknown_agent_is_a_usage_error_on_stderr() {
    let tmp = tempfile::tempdir().expect("tempdir");
    for args in [&["mcp"][..], &["mcp", "generic"], &["mcp", "nobody"]] {
        let out = run(client(tmp.path(), args));
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert_eq!(out.stdout, Vec::<u8>::new());
        assert_ne!(out.stderr, Vec::<u8>::new());
    }
}

/// Codex names its thread in each call, and no variable says where Witty is but the runtime folder here.
#[test]
fn an_mcp_server_answers_on_stdout_and_ends_with_its_stdin() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut cmd = client(tmp.path(), &["mcp", "codex"]);
    let child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = child.spawn().expect("start the MCP server");
    let mut input = child.stdin.take().expect("stdin");
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    writeln!(input, "{ping}").expect("write");
    drop(input);
    let out = child.wait_with_output().expect("the MCP server ends");
    assert_eq!(out.status.code(), Some(0));
    let answer = json(&String::from_utf8(out.stdout).expect("text"));
    assert_eq!(
        answer,
        serde_json::json!({"jsonrpc": "2.0", "id": 1, "result": {}})
    );
    assert_eq!(out.stderr, Vec::<u8>::new());
}
