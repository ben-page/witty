//! Telling an agent that messages wait for it, by running its own command.

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded, unbounded};
use witty_agents::{
    AgentCmd, AgentHost, AgentHostConfig, ClaudeCodeAdapter, ClaudeConfig, CodexAdapter,
    CommandRunner, GenericAdapter, Heard, HostMessaging, SystemRunner, Talk,
};
use witty_core::{
    AdapterId, AgentAdapter, AgentEvent, AgentSessionId, CallerId, CommandOutput, ConsentState,
    ForegroundProcess, MESSAGE_NOTICE, MessagingAnswers, MessagingStore, StoreError, WakeId,
};

use crate::support::*;

/// One command the host runs; the test answers it.
struct Run {
    argv: Vec<String>,
    env: Vec<(String, String)>,
    limit: Duration,
    answer: Sender<Result<String, String>>,
}

impl Run {
    fn succeeds(self) {
        self.answer.send(Ok(String::new())).unwrap();
    }

    fn fails(self, why: &str) {
        self.answer.send(Err(why.into())).unwrap();
    }

    fn env(&self, name: &str) -> Option<&str> {
        let mut found = self.env.iter().filter(|(k, _)| k == name);
        let value = found.next().map(|(_, v)| v.as_str());
        assert!(found.next().is_none(), "{name} is given twice");
        value
    }

    /// The thread it tells.
    fn thread(&self) -> &str {
        &self.argv[3]
    }
}

/// Hands each command to the test and waits for its answer.
struct Asks(Sender<Run>);

impl CommandRunner for Asks {
    fn run(
        &self,
        argv: &[String],
        env: &[(String, String)],
        limit: Duration,
    ) -> Result<String, String> {
        let (answer, answered) = bounded(1);
        let run = Run {
            argv: argv.to_vec(),
            env: env.to_vec(),
            limit,
            answer,
        };
        self.0.send(run).unwrap();
        // A test that ended answers no more.
        answered.recv().unwrap_or_else(|_| Err("gone".into()))
    }

    fn ask(
        &self,
        argv: &[String],
        _: &[(String, String)],
        _: Duration,
    ) -> Result<CommandOutput, String> {
        Err(format!("a wake asks nothing: {argv:?}"))
    }

    fn talk(
        &self,
        argv: &[String],
        _: &[(String, String)],
        _: Duration,
        _: &mut dyn Talk,
    ) -> Result<(), String> {
        Err(format!("a wake does not talk: {argv:?}"))
    }
}

const FIRST: &str = "bbbb0002-bbbb-4bbb-8bbb-0000000000a1";
const SECOND: &str = "bbbb0002-bbbb-4bbb-8bbb-0000000000a2";

/// The Codex sessions the tests' terminals show by name: `one` and `two`.
fn codex_home(dir: &Path) {
    let row = |id: &str, name: &str| format!("{{\"id\":\"{id}\",\"thread_name\":\"{name}\"}}\n");
    let rows = row(FIRST, "one") + &row(SECOND, "two");
    fs::write(dir.join("session_index.jsonl"), rows).unwrap();
}

struct Rig {
    host: Host,
    procs: FakeProcs,
    runs: Receiver<Run>,
    dir: tempfile::TempDir,
    wakes: Cell<u64>,
}

/// A host that knows Codex, whose server has the environment `env`.
fn rig_with(env: &[(&str, &str)]) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    codex_home(dir.path());
    let procs = procs("bash");
    let (tx, runs) = unbounded();
    let codex = CodexAdapter::new(Some(dir.path().into())).with_hook_command(hook_command());
    let messaging = HostMessaging {
        consent: Box::new(MemAnswers::with(&[("codex", ConsentState::Added)])),
        runner: Arc::new(Asks(tx)),
        env: env
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        ..HostMessaging::off()
    };
    let host = start_messaging(
        vec![Arc::new(codex)],
        messaging,
        procs.clone(),
        SHORT,
        &MemStore::default(),
    );
    Rig {
        host,
        procs,
        runs,
        dir,
        wakes: Cell::new(0),
    }
}

fn rig() -> Rig {
    rig_with(&[])
}

pub(crate) fn start_messaging(
    mut adapters: Vec<Arc<dyn AgentAdapter>>,
    messaging: HostMessaging,
    procs: FakeProcs,
    cfg: AgentHostConfig,
    hooks: &MemStore,
) -> Host {
    adapters.push(Arc::new(GenericAdapter::new()));
    let (tx, rx) = unbounded();
    let service = AgentHost::start(
        adapters,
        Box::new(hooks.clone()),
        None,
        Arc::new(ChanSink(tx)),
        Box::new(procs),
        cfg,
        messaging,
    )
    .unwrap();
    Host {
        service,
        rx,
        next_barrier: 1000,
    }
}

/// The Codex process of terminal `n`.
fn codex(n: u64) -> ForegroundProcess {
    process(9000 + u32::try_from(n).unwrap(), "codex")
}

impl Rig {
    /// Codex process `p` runs in front of terminal `n`, which shows session `name`.
    fn codex_in(&self, n: u64, p: ForegroundProcess, name: &str, id: &str) {
        let pid = p.pid;
        self.procs.put(p);
        self.host.send(AgentCmd::TerminalStarted {
            terminal: t(n),
            cwd: None,
            profile_adapter: None,
        });
        self.front(n, pid, false);
        self.shows(n, name, id);
    }

    fn front(&self, n: u64, pid: u32, shell: bool) {
        self.host.send(AgentCmd::Foreground {
            terminal: t(n),
            pid: Some(pid),
            shell,
        });
    }

    fn shows(&self, n: u64, name: &str, id: &str) {
        self.host.send(AgentCmd::TerminalTitle {
            terminal: t(n),
            title: format!("{name} | project"),
        });
        self.host.expect("the session", |e| session(e, id));
    }

    /// The next wake, the first being 1.
    fn wake(&self, n: u64, id: &str) {
        self.wakes.set(self.wakes.get() + 1);
        self.host.send(AgentCmd::Wake {
            terminal: t(n),
            session: AgentSessionId::new(id).unwrap(),
            wake: WakeId::from(self.wakes.get()),
        });
    }

    fn run(&self) -> Run {
        self.runs.recv_timeout(WAIT).unwrap()
    }

    /// The next notice said to be taken: its terminal, session and wake.
    fn taken(&self) -> (u64, String, u64) {
        let ev = self.host.expect("a notice taken", is_taken);
        let AgentEvent::NoticeTaken {
            terminal,
            session,
            wake,
        } = ev
        else {
            unreachable!()
        };
        (terminal.get(), session.to_string(), wake.get())
    }

    /// The next failure told: its terminal, session, wake and reason.
    fn failure(&self) -> (u64, String, u64, String) {
        let ev = self.host.expect("a failure", is_failure);
        let AgentEvent::WakeFailed {
            terminal,
            session,
            wake,
            why,
        } = ev
        else {
            unreachable!()
        };
        (terminal.get(), session.to_string(), wake.get(), why)
    }

    /// Neither a command nor a failure came of what was sent so far.
    fn nothing_more(&mut self) {
        let seen = self.host.barrier();
        assert!(!seen.iter().any(is_failure), "{seen:?}");
        // A command starts on a thread of its own, which could still be on its way.
        let run = self.runs.recv_timeout(Duration::from_millis(100));
        assert!(run.is_err(), "an unexpected command");
    }
}

fn is_taken(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::NoticeTaken { .. })
}

fn is_failure(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::WakeFailed { .. })
}

#[test]
fn codex_is_woken_with_its_uuid() {
    let mut r = rig_with(&[
        ("LANG", "C.UTF-8"),
        ("PATH", "/usr/bin"),
        ("HOME", "/home/server"),
        ("CODEX_HOME", "/home/server/.codex"),
        ("WITTY_TERMINAL_ID", "7"),
        ("WITTY_HOOK_SOCKET", "/run/hooks.sock"),
    ]);
    let program = r.dir.path().join("codex");
    fs::write(&program, "").unwrap();
    let program = program.to_str().unwrap().to_owned();
    let home = r.dir.path().to_str().unwrap().to_owned();
    let env = [
        ("CODEX_HOME", home.as_str()),
        ("PATH", "/opt/node/bin:/usr/bin"),
        ("HOME", "/home/agent"),
        ("SECRET", "x"),
    ];
    let p = ForegroundProcess {
        exe: Some(program.clone()),
        env: env.map(|(k, v)| (k.into(), v.into())).to_vec(),
        ..codex(1)
    };
    r.codex_in(1, p, "one", FIRST);
    r.wake(1, FIRST);
    let run = r.run();
    assert_eq!(
        run.argv,
        [
            &program,
            "queue",
            "--thread",
            FIRST,
            "--message",
            MESSAGE_NOTICE
        ]
    );
    let mut given = run.env.clone();
    given.sort();
    let expected = [
        ("CODEX_HOME", home.as_str()),
        ("HOME", "/home/agent"),
        ("LANG", "C.UTF-8"),
        ("PATH", "/opt/node/bin:/usr/bin"),
    ];
    assert_eq!(
        given,
        expected.map(|(k, v)| (k.to_owned(), v.to_owned())),
        "the server's, but for what the agent's process has and what is Witty's own"
    );
    assert_eq!(run.limit, Duration::from_secs(10));
    run.succeeds();
    r.nothing_more();
}

/// The agent's process has no `CODEX_HOME`: the server's own says nothing about that agent.
#[test]
fn a_variable_the_agent_does_not_have_is_not_the_servers() {
    let r = rig_with(&[("CODEX_HOME", "/home/server/.codex"), ("PATH", "/usr/bin")]);
    r.codex_in(1, codex(1), "one", FIRST);
    r.wake(1, FIRST);
    let run = r.run();
    assert_eq!(run.env("CODEX_HOME"), None);
    assert_eq!(run.env("PATH"), Some("/usr/bin"));
}

/// An update can move or remove the file that the running agent was started from.
#[test]
fn a_program_that_is_gone_is_looked_up_by_its_name() {
    let r = rig();
    let p = ForegroundProcess {
        exe: Some("/no/such/folder/codex".into()),
        ..codex(1)
    };
    r.codex_in(1, p, "one", FIRST);
    r.wake(1, FIRST);
    assert_eq!(r.run().argv[0], "codex");
}

#[test]
fn a_failed_command_is_tried_once_more_then_reported() {
    let mut r = rig();
    r.codex_in(1, codex(1), "one", FIRST);
    r.wake(1, FIRST);
    r.run().fails("busy");
    let again = r.run();
    assert_eq!(again.thread(), FIRST);
    again.fails("still busy");
    let told = (1, FIRST.to_owned(), 1, "still busy".to_owned());
    assert_eq!(r.failure(), told);
    r.nothing_more();

    r.wake(1, FIRST);
    r.run().fails("busy");
    r.run().succeeds();
    assert_eq!(r.taken(), (1, FIRST.to_owned(), 2));
    r.nothing_more();
}

#[test]
fn a_slow_command_does_not_hold_up_another_terminal() {
    let r = rig();
    r.codex_in(1, codex(1), "one", FIRST);
    r.codex_in(2, codex(2), "two", SECOND);
    r.wake(1, FIRST);
    let slow = r.run();
    r.wake(2, SECOND);
    let other = r.run();
    assert_eq!((slow.thread(), other.thread()), (FIRST, SECOND));
    other.succeeds();
    slow.succeeds();
}

#[test]
fn at_most_four_commands_run_at_once_and_the_rest_wait_their_turn() {
    let mut r = rig();
    for n in 1..=6 {
        r.codex_in(n, codex(n), "one", FIRST);
    }
    for n in 1..=6 {
        r.wake(n, FIRST);
    }
    // A second notice for one that still waits is the same notice.
    r.wake(6, FIRST);
    let mut running: Vec<Run> = (0..4).map(|_| r.run()).collect();
    r.nothing_more();
    running.pop().unwrap().succeeds();
    running.push(r.run());
    r.nothing_more();
    running.pop().unwrap().succeeds();
    running.push(r.run());
    for run in running {
        run.succeeds();
    }
    r.nothing_more();
}

/// Many messages to one agent take one place, and at most one more command follows for those that came meanwhile.
#[test]
fn one_command_runs_per_terminal_and_another_terminal_gets_its_turn() {
    let mut r = rig();
    r.codex_in(1, codex(1), "one", FIRST);
    r.codex_in(2, codex(2), "two", SECOND);
    for _ in 0..5 {
        r.wake(1, FIRST);
    }
    let first = r.run();
    r.wake(2, SECOND);
    let other = r.run();
    assert_eq!((first.thread(), other.thread()), (FIRST, SECOND));
    r.nothing_more();
    first.succeeds();
    assert_eq!(r.taken(), (1, FIRST.to_owned(), 1));
    let follow_up = r.run();
    assert_eq!(follow_up.thread(), FIRST);
    r.nothing_more();
    follow_up.succeeds();
    assert_eq!(r.taken(), (1, FIRST.to_owned(), 5), "for all that waited");
    other.succeeds();
    assert_eq!(r.taken(), (2, SECOND.to_owned(), 6));
    r.nothing_more();
}

/// What came while a command ran has a command of its own, whatever becomes of the first.
#[test]
fn a_wake_after_a_failed_one_is_tried_by_itself() {
    let mut r = rig();
    r.codex_in(1, codex(1), "one", FIRST);
    r.wake(1, FIRST);
    let first = r.run();
    r.wake(1, FIRST);
    r.nothing_more();
    first.fails("busy");
    r.run().fails("still busy");
    assert_eq!(r.failure().2, 1);
    r.run().fails("busy");
    r.run().succeeds();
    assert_eq!(r.taken(), (1, FIRST.to_owned(), 2));
    r.nothing_more();
}

/// `/new` in Codex: the process runs another session. The sender hears of it, and nothing runs for the old one.
#[test]
fn a_session_the_agent_left_is_not_woken() {
    let mut r = rig();
    r.codex_in(1, codex(1), "one", FIRST);
    r.shows(1, "two", SECOND);
    r.wake(1, FIRST);
    let (terminal, session, wake, why) = r.failure();
    assert_eq!((terminal, session.as_str(), wake), (1, FIRST, 1));
    assert!(why.contains("session"), "{why}");
    r.nothing_more();
}

#[test]
fn a_wake_for_an_agent_that_was_replaced_is_dropped() {
    let mut r = rig();
    r.codex_in(1, codex(1), "one", FIRST);
    // While its command runs, and before one starts.
    r.wake(1, FIRST);
    let run = r.run();
    r.procs.put(codex(2));
    r.front(1, codex(2).pid, false);
    r.host.barrier();
    run.fails("no such thread");
    r.wake(1, FIRST);
    r.nothing_more();

    r.host.send(AgentCmd::TerminalEnded { terminal: t(1) });
    r.wake(1, FIRST);
    r.nothing_more();
}

/// Its process ended and the server has not said so yet.
#[test]
fn an_agent_that_is_gone_is_not_woken() {
    let mut r = rig();
    r.codex_in(1, codex(1), "one", FIRST);
    r.procs.put(ForegroundProcess {
        start_ticks: 99,
        ..codex(1)
    });
    r.wake(1, FIRST);
    r.nothing_more();
}

#[test]
fn an_agent_stopped_behind_the_shell_is_still_woken() {
    let r = rig();
    r.codex_in(1, codex(1), "one", FIRST);
    r.front(1, std::process::id(), true);
    r.wake(1, FIRST);
    assert_eq!(r.run().thread(), FIRST);
}

/// How the host says at start which agents exchange messages.
fn announced(consent: Box<dyn MessagingStore>) -> Vec<(String, bool, CallerId, bool)> {
    let messaging = HostMessaging {
        consent,
        ..HostMessaging::off()
    };
    let claude = ClaudeCodeAdapter::new(ClaudeConfig {
        config_dir: "/no/such/.claude".into(),
        hook_command: hook_command(),
    });
    let codex = CodexAdapter::new(None).with_hook_command(hook_command());
    let adapters: Vec<Arc<dyn AgentAdapter>> = vec![Arc::new(claude), Arc::new(codex)];
    let mut h = start_messaging(
        adapters,
        messaging,
        procs("bash"),
        SHORT,
        &MemStore::default(),
    );
    let told = h.barrier().into_iter().map(|e| match e {
        AgentEvent::Messaging {
            adapter,
            name,
            on,
            change: None,
            caller,
            waits,
        } => {
            let named = match adapter.as_str() {
                "codex" => "Codex",
                _ => "Claude Code",
            };
            assert_eq!(name, named);
            (adapter.to_string(), on, caller, waits)
        }
        other => panic!("{other:?}"),
    });
    told.collect()
}

/// Its file was damaged.
struct Broken;

impl MessagingStore for Broken {
    fn load(&self) -> Result<MessagingAnswers, StoreError> {
        Err(StoreError::Corrupt("moved aside".into()))
    }
    fn save(&self, _: &MessagingAnswers) -> Result<(), StoreError> {
        panic!("no answer was given")
    }
}

#[test]
fn messages_are_on_only_with_a_stored_yes() {
    let said = |claude, codex| {
        vec![
            ("claude-code".to_owned(), claude, CallerId::Terminal, true),
            ("codex".to_owned(), codex, CallerId::Session, false),
        ]
    };
    let store = |items: &[_]| Box::new(MemAnswers::with(items));
    assert_eq!(announced(store(&[])), said(false, false));
    let answers = [
        ("codex", ConsentState::Added),
        ("claude-code", ConsentState::Never),
    ];
    assert_eq!(announced(store(&answers)), said(false, true));

    assert_eq!(announced(Box::new(Broken)), said(false, false));
}

fn off(id: &str) -> AgentCmd {
    AgentCmd::TurnMessagesOff {
        adapter: AdapterId::new(id).unwrap(),
    }
}

/// The wakes that wait for their turn go with the kind's messages, and what a running command is for is not tried again.
#[test]
fn messages_turned_off_end_the_wakes_of_that_kind() {
    let mut r = rig();
    r.codex_in(1, codex(1), "one", FIRST);
    r.wake(1, FIRST);
    let first = r.run();
    r.wake(1, FIRST);
    r.host.send(off("codex"));
    r.host.barrier();
    first.succeeds();
    assert_eq!(r.taken().2, 1);
    r.nothing_more();
}

#[test]
fn a_failed_wake_is_not_tried_again_once_messages_are_off() {
    let mut r = rig();
    r.codex_in(1, codex(1), "one", FIRST);
    r.wake(1, FIRST);
    let first = r.run();
    r.host.send(off("codex"));
    r.host.barrier();
    first.fails("busy");
    r.nothing_more();
    // The server may have asked for this one before it heard.
    r.wake(1, FIRST);
    r.nothing_more();
}

fn sh(script: &str, env: &[(&str, &str)], limit: Duration) -> Result<String, String> {
    let argv = ["/bin/sh", "-c", script].map(str::to_owned);
    let env: Vec<_> = env
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    SystemRunner.run(&argv, &env, limit)
}

/// Whether process `pid` still runs: not gone, and no zombie.
fn runs(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .is_ok_and(|s| !s.rsplit(") ").next().unwrap_or_default().starts_with('Z'))
}

/// The default limit is ten seconds (`codex_is_woken_with_its_uuid`); here it is short.
#[test]
fn a_command_that_hangs_is_killed_after_ten_seconds() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pids");
    let script = format!(
        "/bin/sleep 1000 & echo $$ $! > '{}'; echo half; wait",
        file.display()
    );
    let mut limit = Duration::from_millis(200);
    // On a loaded machine the shell may not get that far in time.
    let pids: Vec<u32> = loop {
        let why = sh(&script, &[], limit).unwrap_err();
        assert!(why.contains("did not finish"), "{why}");
        let written = fs::read_to_string(&file).unwrap_or_default();
        if written.ends_with('\n') {
            break written
                .split_whitespace()
                .map(|p| p.parse().unwrap())
                .collect();
        }
        limit *= 2;
        assert!(limit < WAIT, "the shell wrote no pids");
    };
    assert_eq!(pids.len(), 2);
    assert!(
        !Path::new(&format!("/proc/{}", pids[0])).exists(),
        "the command itself is reaped"
    );
    let deadline = Instant::now() + WAIT;
    while runs(pids[1]) {
        assert!(Instant::now() < deadline, "what it started still runs");
        std::thread::yield_now();
    }
}

/// A command can leave a daemon behind that keeps its output open. That is not waited for, and it lives on.
#[test]
fn what_a_finished_command_leaves_running_is_left_alone() {
    let out = sh("/bin/sleep 1000 & echo $!", &[], WAIT).unwrap();
    let pid: u32 = out.trim().parse().unwrap();
    assert!(runs(pid));
    let kill = std::process::Command::new("kill").arg(out.trim()).status();
    assert!(kill.unwrap().success());
}

#[test]
fn a_command_gets_the_given_environment_alone_and_no_input() {
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    let script = r#"read -r line; printf '%s' "$CARGO_MANIFEST_DIR$GIVEN$line""#;
    assert_eq!(sh(script, &[("GIVEN", "yes")], WAIT).unwrap(), "yes");
}

#[test]
fn a_program_named_without_a_folder_is_found_on_the_given_path() {
    let dir = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("/bin/sh", dir.path().join("wakes")).unwrap();
    let argv = ["wakes", "-c", "echo found"].map(str::to_owned);
    let path = dir.path().to_str().unwrap().to_owned();
    let out = SystemRunner.run(&argv, &[("PATH".into(), path)], WAIT);
    assert_eq!(out.unwrap(), "found\n");
}

#[test]
fn a_flood_of_output_is_read_and_cut() {
    let flood = "/usr/bin/head -c 3000000 /dev/zero";
    let out = sh(flood, &[], WAIT).unwrap();
    assert!(!out.is_empty() && out.len() <= 64 * 1024, "{}", out.len());
    let why = sh(&format!("{flood} | /usr/bin/tr '\\0' x; exit 1"), &[], WAIT).unwrap_err();
    assert!(why.len() < 512, "{}", why.len());
}

/// A program can colour its words, name the window or draw a progress line even where nobody looks.
#[test]
fn a_reason_has_no_escape_codes() {
    let fails = |printed: &str| {
        let script = format!("printf '{printed}' >&2; exit 1");
        sh(&script, &[], WAIT).unwrap_err()
    };
    let coloured =
        r"\033[33mwarning\033[0m: old\n\033[1;31mError:\033[0m no \033[4mrollout\033[m found\n";
    assert_eq!(fails(coloured), "sh: no rollout found");
    assert_eq!(
        fails(r"\033]0;codex\007\033]8;;http://x\033\\Error: a\tb\a\033(B\n"),
        "sh: a b"
    );
    assert_eq!(fails(r"working\rError: gone\r\n"), "sh: gone");
    // One that never ends hides its own line at most.
    assert_eq!(fails(r"\033[31\n\033]0;x\nplain \033"), "sh: plain");
    assert_eq!(fails(r"\033[0m\n"), "sh failed (exit 1)");
}

#[test]
fn a_failure_says_in_one_short_line_why() {
    let error = "Error: failed to queue: no rollout found for thread id x (code -32603)";
    let script = format!("echo warning >&2; echo '{error}' >&2; echo '  at more' >&2; exit 1");
    assert_eq!(
        sh(&script, &[], WAIT).unwrap_err(),
        "sh: failed to queue: no rollout found for thread id x (code -32603)"
    );
    assert_eq!(
        sh("echo; echo first; echo second; exit 1", &[], WAIT).unwrap_err(),
        "sh: first"
    );
    assert_eq!(sh("exit 7", &[], WAIT).unwrap_err(), "sh failed (exit 7)");
    let killed = sh("kill -9 $$", &[], WAIT).unwrap_err();
    assert!(killed.starts_with("sh failed ("), "{killed}");

    // A program from before it had the command answers with its usage.
    let old = sh(
        "echo \"error: unexpected argument '--thread' found\" >&2; exit 2",
        &[],
        WAIT,
    );
    let old = old.unwrap_err();
    assert!(old.contains("'sh -c'") && old.contains("Updating"), "{old}");

    let argv = ["/no/such/codex", "queue"].map(str::to_owned);
    let missing = SystemRunner.run(&argv, &[], WAIT).unwrap_err();
    assert_eq!(missing, "codex was not found");
}

/// No answer is not a "no": who asks whether something is there must not take a command that hung for one. The two
/// outputs stay apart, and the reason is on the second.
#[test]
fn a_question_tells_a_no_from_no_answer() {
    let ask = |script: &str| {
        let argv = ["/bin/sh", "-c", script].map(str::to_owned);
        SystemRunner.ask(&argv, &[], Duration::from_millis(500))
    };
    let said = |code, stdout: &str, stderr: &str| {
        let (stdout, stderr) = (stdout.to_owned(), stderr.to_owned());
        Ok(CommandOutput {
            code,
            stdout,
            stderr,
        })
    };
    assert_eq!(
        ask("echo old key >&2; echo here"),
        said(0, "here\n", "old key\n")
    );
    assert_eq!(
        ask("echo so far; echo none >&2; exit 1"),
        said(1, "so far\n", "none\n")
    );
    assert_eq!(
        sh("echo so far; echo none >&2; exit 1", &[], WAIT),
        Err("sh: none".to_owned())
    );
    assert!(ask("kill -9 $$").is_err());
    assert!(
        ask("while :; do :; done")
            .unwrap_err()
            .contains("did not finish")
    );
    let missing = ["/no/such/program".to_owned()];
    let gone = SystemRunner.ask(&missing, &[], Duration::from_secs(1));
    assert_eq!(gone, Err("program was not found".to_owned()));
}

/// An agent's command can answer for the folder that it runs in, and the server can have been started in any.
#[test]
fn a_command_runs_in_the_root_folder() {
    assert_eq!(sh("pwd -P", &[], WAIT), Ok("/\n".to_owned()));
}

/// Says "one", and "two" once it hears "a"; it is over with "b".
#[derive(Default)]
struct Chat(String);

impl Talk for Chat {
    fn start(&mut self) -> Vec<u8> {
        b"one\n".to_vec()
    }

    fn hear(&mut self, said: &[u8]) -> Heard {
        self.0 += std::str::from_utf8(said).unwrap();
        match self.0.as_str() {
            "a\n" => Heard::Say(b"two\n".to_vec()),
            "a\nb\n" => Heard::Over(Ok(())),
            other => Heard::Over(Err(format!("heard {other:?}"))),
        }
    }
}

#[test]
fn a_talk_goes_on_until_one_side_ends_it() {
    let talk = |script: &str| {
        let argv = ["/bin/sh", "-c", script].map(str::to_owned);
        let started = Instant::now();
        let result =
            SystemRunner.talk(&argv, &[], Duration::from_millis(700), &mut Chat::default());
        assert!(started.elapsed() < Duration::from_secs(10));
        result
    };
    // It stays, as a server does: the end of the talk ends it.
    let server = r#"read x; [ "$x" = one ] && echo a; read x; [ "$x" = two ] && echo b; read x"#;
    assert_eq!(talk(server), Ok(()));
    assert_eq!(talk("echo z; read x"), Err("heard \"z\\n\"".to_owned()));
    assert_eq!(talk("exit 0"), Err("sh ended without an answer".to_owned()));
    assert!(
        talk("while :; do read x; done")
            .unwrap_err()
            .contains("did not finish")
    );
}

/// A talk that says `.0` and takes any answer for the end.
struct Says(Vec<u8>);

impl Talk for Says {
    fn start(&mut self) -> Vec<u8> {
        self.0.clone()
    }

    fn hear(&mut self, said: &[u8]) -> Heard {
        Heard::Over(Err(String::from_utf8_lossy(said).into_owned()))
    }
}

/// What does not fit into the pipe waits for a command that never reads it, but no longer than the talk may take.
#[test]
fn a_talk_with_one_that_does_not_read_ends_in_time() {
    let argv = ["/bin/sh", "-c", "exec /bin/sleep 5"].map(str::to_owned);
    let start = Instant::now();
    let limit = Duration::from_millis(300);
    let ended = SystemRunner.talk(&argv, &[], limit, &mut Says(vec![b'x'; 1 << 20]));
    let took = start.elapsed();
    assert!(took < Duration::from_secs(3), "{took:?}");
    assert!(ended.unwrap_err().contains("did not finish"));
}

#[test]
fn a_talk_is_held_in_the_root_folder() {
    let argv = ["/bin/sh", "-c", "pwd -P"].map(str::to_owned);
    let ended = SystemRunner.talk(&argv, &[], WAIT, &mut Says(Vec::new()));
    assert_eq!(ended, Err("/\n".to_owned()));
}

/// An agent found again, as after an upgrade, has no session until its title matches. A wake before that fails, so the
/// server asks for none.
#[test]
fn a_wake_before_the_session_shows_fails() {
    let r = rig();
    let p = codex(1);
    let pid = p.pid;
    r.procs.put(p);
    r.host.send(AgentCmd::TerminalStarted {
        terminal: t(1),
        cwd: None,
        profile_adapter: None,
    });
    r.front(1, pid, false);
    r.wake(1, FIRST);
    let why = "its session changed in the meantime".to_owned();
    assert_eq!(r.failure(), (1, FIRST.to_owned(), 1, why));
}
