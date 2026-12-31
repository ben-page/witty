//! Turning messages between agents on and off: the question, the agent's own commands, its settings file, and what the
//! host remembers.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_agents::{
    AgentCmd, ClaudeCodeAdapter, ClaudeConfig, CodexAdapter, CommandRunner, HostMessaging, Talk,
};
use witty_core::{
    AdapterId, AgentAdapter, AgentEvent, AskedIn, ConsentChoiceCore, ConsentState,
    ForegroundProcess, GlobalIntegration, TerminalId, WindowId, shell_line,
};

use crate::support::*;
use crate::wake::start_messaging;

const EXE: &str = "/opt/witty/witty-server";
const CLAUDE_ADD: &str =
    "claude mcp add --scope user witty -- /opt/witty/witty-server mcp claude-code";
const CLAUDE_CHECK: &str = "claude mcp get witty";
const CLAUDE_REMOVE: &str = "claude mcp remove --scope user witty";
const CODEX_ADD: &str = "codex mcp add witty -- /opt/witty/witty-server mcp codex";
const CODEX_CHECK: &str = "codex mcp get witty --json";
const CODEX_REMOVE: &str = "codex mcp remove witty";
const CODEX_RELOAD: &str = "codex app-server proxy";

/// A program of the user's own under Witty's name.
const USERS_OWN: &str = "npx witty-mcp";

/// Both agents' commands, as far as Witty uses them: each has one entry named `witty`, or none.
#[derive(Default)]
struct Vendors {
    /// The entry's command line, by the program that has it.
    entries: HashMap<String, String>,
    /// What ran, in order, with whether Claude's settings had the waiting hook just then.
    ran: Vec<(String, bool)>,
    /// The environment of the last command.
    env: Vec<(String, String)>,
    /// The commands that fail, with why. They do nothing.
    broken: HashMap<String, String>,
}

/// Where each command is told, and where the word comes from.
type Gate = (Sender<String>, Receiver<()>);

/// Runs the commands of [`Vendors`]. No real program is ever run.
#[derive(Clone)]
struct Fakes {
    vendors: Arc<Mutex<Vendors>>,
    settings: PathBuf,
    /// Tells each command, and waits for a word before it goes on, once there is someone to give it.
    gate: Arc<Mutex<Option<Gate>>>,
}

impl Fakes {
    fn note(&self, argv: &[String], env: &[(String, String)]) -> Result<String, String> {
        let line = shell_line(argv);
        let gate = self.gate.lock().unwrap().clone();
        if let Some((started, go)) = gate {
            let _ = started.send(line.clone());
            let _ = go.recv();
        }
        let hooked = fs::read_to_string(&self.settings).is_ok_and(|s| s.contains("--wait;"));
        let mut v = self.vendors.lock().unwrap();
        v.ran.push((line.clone(), hooked));
        v.env = env.to_vec();
        v.broken.get(&line).cloned().map_or(Ok(line), Err)
    }
}

impl CommandRunner for Fakes {
    fn run(
        &self,
        argv: &[String],
        env: &[(String, String)],
        _: Duration,
    ) -> Result<String, String> {
        self.note(argv, env)?;
        let mut v = self.vendors.lock().unwrap();
        let words: Vec<&str> = argv.iter().map(String::as_str).collect();
        match words.as_slice() {
            [program, "mcp", "add", .., "--", exe, mcp, id] => {
                v.entries
                    .insert((*program).into(), format!("{exe} {mcp} {id}"));
            }
            [program, "mcp", "remove", .., "witty"] => {
                v.entries.remove(*program).ok_or("no such server")?;
            }
            _ => return Err(format!("not a command of Witty's: {argv:?}")),
        }
        Ok(String::new())
    }

    fn ask(
        &self,
        argv: &[String],
        env: &[(String, String)],
        _: Duration,
    ) -> Result<Option<String>, String> {
        let line = self.note(argv, env)?;
        let v = self.vendors.lock().unwrap();
        let entry = |program: &str| {
            let (command, words) = v.entries.get(program)?.split_once(' ')?;
            Some((command.to_owned(), words.to_owned()))
        };
        Ok(match line.as_str() {
            CLAUDE_CHECK => entry("claude").map(|(command, words)| {
                format!("witty:\n  Scope: User config\n  Type: stdio\n  Command: {command}\n  Args: {words}\n")
            }),
            CODEX_CHECK => entry("codex").map(|(command, words)| {
                let words: Vec<&str> = words.split(' ').collect();
                let transport = serde_json::json!({"type": "stdio", "command": command, "args": words, "env": null});
                serde_json::json!({"name": "witty", "transport": transport}).to_string()
            }),
            _ => return Err(format!("not a question of Witty's: {argv:?}")),
        })
    }

    fn talk(
        &self,
        argv: &[String],
        env: &[(String, String)],
        _: Duration,
        talk: &mut dyn Talk,
    ) -> Result<(), String> {
        assert_eq!(self.note(argv, env)?, CODEX_RELOAD);
        assert!(talk.start().starts_with(b"GET / HTTP/1.1\r\n"));
        Ok(())
    }
}

/// A host that knows both kinds, with their configuration in a folder of its own.
struct Rig {
    host: Host,
    procs: FakeProcs,
    fakes: Fakes,
    answers: MemAnswers,
    hooks: MemStore,
    dir: tempfile::TempDir,
}

/// The activity hook was refused, so that no question about it comes between.
fn no_hooks() -> MemStore {
    let never = |id| (AdapterId::new(id).unwrap(), ConsentState::Never);
    MemStore(Arc::new(Mutex::new(vec![
        never("claude-code"),
        never("codex"),
    ])))
}

fn rig() -> Rig {
    rig_with(&[], no_hooks())
}

/// `answers` about messages and `hooks` about the activity hooks are stored.
fn rig_with(answers: &[(&str, ConsentState)], hooks: MemStore) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let procs = procs("bash");
    procs.set_clock("boot", 1000);
    let fakes = Fakes {
        vendors: Arc::default(),
        settings: dir.path().join("settings.json"),
        gate: Arc::default(),
    };
    let answers = MemAnswers::with(answers);
    let host = started(&dir, &procs, &fakes, &answers, &hooks);
    Rig {
        host,
        procs,
        fakes,
        answers,
        hooks,
        dir,
    }
}

fn started(
    dir: &tempfile::TempDir,
    procs: &FakeProcs,
    fakes: &Fakes,
    answers: &MemAnswers,
    hooks: &MemStore,
) -> Host {
    let hook: Vec<String> = vec![EXE.into(), "hook".into()];
    let claude = ClaudeCodeAdapter::new(ClaudeConfig {
        config_dir: dir.path().into(),
        hook_command: hook.clone(),
    });
    let codex = CodexAdapter::new(Some(dir.path().into())).with_hook_command(hook);
    let adapters: Vec<Arc<dyn AgentAdapter>> = vec![Arc::new(claude), Arc::new(codex)];
    let env = [
        ("PATH", "/server/bin"),
        ("CLAUDE_CONFIG_DIR", dir.path().to_str().unwrap()),
        ("CODEX_HOME", ""),
        ("WITTY_TERMINAL_ID", "7"),
    ];
    let messaging = HostMessaging {
        consent: Box::new(answers.clone()),
        runner: Arc::new(fakes.clone()),
        env: env.map(|(k, v)| (k.to_owned(), v.to_owned())).to_vec(),
        ..HostMessaging::off()
    };
    let mut cfg = SHORT;
    cfg.save_retry = Duration::from_millis(20);
    let mut host = start_messaging(adapters, messaging, procs.clone(), cfg, hooks);
    host.barrier();
    host
}

/// A question as the host put it.
#[derive(Debug)]
struct Asked {
    ask: AskedIn,
    adapter: String,
    number: u64,
    command: String,
    settings: Option<GlobalIntegration>,
}

fn is_asked(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::MessagesConsentNeeded { .. })
}

fn asked(ev: AgentEvent) -> Asked {
    let AgentEvent::MessagesConsentNeeded {
        ask,
        adapter,
        question,
        command,
        settings,
        ..
    } = ev
    else {
        panic!("not a question: {ev:?}")
    };
    Asked {
        ask,
        adapter: adapter.to_string(),
        number: question,
        command,
        settings,
    }
}

fn window() -> WindowId {
    WindowId::from(3)
}

fn id(adapter: &str) -> AdapterId {
    AdapterId::new(adapter).unwrap()
}

fn is_on(ev: &AgentEvent) -> bool {
    matches!(ev, AgentEvent::Messaging { on: true, .. })
}

fn notices(seen: &[AgentEvent]) -> Vec<&str> {
    let text = seen.iter().filter_map(|e| match e {
        AgentEvent::Notice(text) => Some(text.as_str()),
        _ => None,
    });
    text.collect()
}

fn restarts(seen: &[AgentEvent]) -> Vec<(u64, bool)> {
    let told = seen.iter().filter_map(|e| match e {
        AgentEvent::NeedsRestart { terminal, needed } => Some((terminal.get(), *needed)),
        _ => None,
    });
    told.collect()
}

impl Rig {
    /// Clicks the switch of `adapter`, and gives the question that comes.
    fn ask(&self, adapter: &str) -> Asked {
        self.click(adapter);
        asked(self.host.expect("a question about messages", is_asked))
    }

    fn click(&self, adapter: &str) {
        self.host.send(AgentCmd::AskMessages {
            adapter: id(adapter),
            window: window(),
        });
    }

    fn answer(&self, q: &Asked, choice: ConsentChoiceCore) {
        self.host.send(AgentCmd::MessagesConsent {
            adapter: id(&q.adapter),
            question: q.number,
            choice,
        });
    }

    fn turn_off(&self, adapter: &str) {
        self.host.send(AgentCmd::TurnMessagesOff {
            adapter: id(adapter),
        });
    }

    /// Turns messages on for `adapter`, and gives what the host told until they were.
    fn turn_on(&self, adapter: &str) -> Vec<AgentEvent> {
        let q = self.ask(adapter);
        self.answer(&q, ConsentChoiceCore::Add);
        self.host.collect_until("messages on", is_on)
    }

    /// Agent `name` runs in front of terminal `n` since `ticks`.
    fn agent(&self, n: u64, name: &str, ticks: u64) {
        let pid = 9000 + u32::try_from(n).unwrap();
        self.agent_is(
            n,
            ForegroundProcess {
                start_ticks: ticks,
                ..process(pid, name)
            },
        );
    }

    fn agent_is(&self, n: u64, p: ForegroundProcess) {
        let pid = Some(p.pid);
        self.procs.put(p);
        self.host.send(AgentCmd::TerminalStarted {
            terminal: t(n),
            cwd: None,
            profile_adapter: None,
        });
        self.host.send(AgentCmd::Foreground {
            terminal: t(n),
            pid,
            shell: false,
        });
    }

    fn vendors(&self) -> std::sync::MutexGuard<'_, Vendors> {
        self.fakes.vendors.lock().unwrap()
    }

    /// `program`'s entry named `witty` runs `command`.
    fn has_entry(&self, program: &str, command: &str) {
        self.vendors()
            .entries
            .insert(program.into(), command.into());
    }

    fn entry(&self, program: &str) -> Option<String> {
        self.vendors().entries.get(program).cloned()
    }

    fn breaks(&self, command: &str, why: &str) {
        self.vendors().broken.insert(command.into(), why.into());
    }

    /// The commands that ran since the last call.
    fn ran(&self) -> Vec<String> {
        let ran = std::mem::take(&mut self.vendors().ran);
        ran.into_iter().map(|(line, _)| line).collect()
    }

    fn settings(&self) -> Option<String> {
        fs::read_to_string(&self.fakes.settings).ok()
    }

    /// Waits until `is` holds of what the threads change.
    fn until(&self, what: &str, is: impl Fn(&Self) -> bool) {
        let deadline = std::time::Instant::now() + WAIT;
        while !is(self) {
            assert!(std::time::Instant::now() < deadline, "not in time: {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Holds up every command from now on: each is told, and goes on with a word.
    fn hold(&self) -> (Receiver<String>, Sender<()>) {
        let (started, told) = unbounded();
        let (go, wait) = unbounded();
        *self.fakes.gate.lock().unwrap() = Some((started, wait));
        (told, go)
    }

    /// The host ends, and another one starts with what is stored.
    fn restart(&mut self) {
        self.host.barrier();
        let next = started(
            &self.dir,
            &self.procs,
            &self.fakes,
            &self.answers,
            &self.hooks,
        );
        self.host = next;
    }
}

#[test]
fn add_runs_the_command_checks_it_then_writes_the_settings() {
    let r = rig();
    let q = r.ask("claude-code");
    assert_eq!(q.ask, AskedIn::Window(window()));
    let folder = r.dir.path().to_str().unwrap();
    assert_eq!(
        q.command,
        format!("CLAUDE_CONFIG_DIR={folder} {CLAUDE_ADD}")
    );
    let settings = q.settings.as_ref().unwrap();
    assert_eq!(settings.path, format!("{folder}/settings.json"));
    assert_eq!(r.ran(), Vec::<String>::new(), "a question changes nothing");
    assert_eq!(r.settings(), None);

    r.answer(&q, ConsentChoiceCore::Add);
    let seen = r.host.collect_until("messages on", is_on);
    assert_eq!(notices(&seen), Vec::<&str>::new());
    let ran: Vec<(String, bool)> = r.vendors().ran.clone();
    let steps = [CLAUDE_CHECK, CLAUDE_ADD, CLAUDE_CHECK];
    assert_eq!(ran, steps.map(|s| (s.to_owned(), false)), "then the file");
    let written: serde_json::Value = serde_json::from_str(&r.settings().unwrap()).unwrap();
    let shown: serde_json::Value = serde_json::from_str(&settings.addition).unwrap();
    assert_eq!(written, shown);
    assert_eq!(r.answers.state("claude-code"), Some(ConsentState::Added));
}

/// The commands change the configuration that the shown file belongs to: the server's.
#[test]
fn the_commands_get_the_servers_environment_and_the_agents_path() {
    let r = rig();
    let mut p = process(9001, "codex");
    p.env = vec![
        ("PATH".into(), "/agent/bin".into()),
        ("CODEX_HOME".into(), "/elsewhere".into()),
    ];
    r.agent_is(1, p);
    let q = r.ask("codex");
    assert_eq!(q.command, CODEX_ADD);
    assert_eq!(q.settings, None);
    r.answer(&q, ConsentChoiceCore::Add);
    r.host.expect("messages on", is_on);
    let mut env = r.vendors().env.clone();
    env.sort();
    let folder = r.dir.path().to_str().unwrap();
    let expected = [("CLAUDE_CONFIG_DIR", folder), ("PATH", "/agent/bin")];
    assert_eq!(env, expected.map(|(k, v)| (k.to_owned(), v.to_owned())));
}

#[test]
fn a_failed_settings_write_removes_the_entry_and_says_so() {
    let r = rig();
    let q = r.ask("claude-code");
    // Someone writes the file while the commands run.
    let (told, go) = r.hold();
    r.answer(&q, ConsentChoiceCore::Add);
    assert_eq!(told.recv_timeout(WAIT).unwrap(), CLAUDE_CHECK);
    fs::write(&r.fakes.settings, "{\"model\":\"opus\"}").unwrap();
    for _ in 0..5 {
        go.send(()).unwrap();
    }
    let ev = r.host.expect("a notice", is_notice);
    let told = format!("{ev:?}");
    assert!(
        told.contains("Could not turn on messages for Claude Code"),
        "{told}"
    );
    assert!(
        told.contains("changed while Witty prepared the change"),
        "{told}"
    );
    assert_eq!(r.entry("claude"), None);
    let steps = [
        CLAUDE_CHECK,
        CLAUDE_ADD,
        CLAUDE_CHECK,
        CLAUDE_CHECK,
        CLAUDE_REMOVE,
    ];
    assert_eq!(r.ran(), steps);
    assert_eq!(r.settings().unwrap(), "{\"model\":\"opus\"}");
    assert_eq!(r.answers.items(), []);
}

/// A late Add allows only what was shown.
#[test]
fn a_file_that_changed_since_the_question_stops_it_before_any_command() {
    let r = rig();
    let q = r.ask("claude-code");
    fs::write(&r.fakes.settings, "{}").unwrap();
    r.answer(&q, ConsentChoiceCore::Add);
    r.host.expect("a notice", is_notice);
    assert_eq!(r.ran(), Vec::<String>::new());
    assert_eq!(r.settings().unwrap(), "{}");
}

/// Nor does an Add for an earlier question, or a second one. What a wrong one had started would run beside the last
/// question here, or in its place.
#[test]
fn an_answer_to_another_question_allows_nothing() {
    let r = rig();
    let old = r.ask("claude-code");
    let new = r.ask("claude-code");
    assert_ne!(old.number, new.number);
    r.answer(&old, ConsentChoiceCore::Add);
    r.answer(&new, ConsentChoiceCore::NotNow);
    r.answer(&new, ConsentChoiceCore::Add);
    let last = r.ask("claude-code");
    assert_eq!(r.ran(), Vec::<String>::new());
    r.answer(&last, ConsentChoiceCore::Add);
    let seen = r.host.collect_until("messages on", is_on);
    assert_eq!(notices(&seen), Vec::<&str>::new());
    let adds = r.ran().iter().filter(|c| c.contains(" add ")).count();
    assert_eq!(adds, 1);
}

#[test]
fn an_existing_witty_server_of_the_users_is_never_replaced() {
    for (kind, program, check) in [
        ("claude-code", "claude", CLAUDE_CHECK),
        ("codex", "codex", CODEX_CHECK),
    ] {
        let r = rig();
        r.has_entry(program, USERS_OWN);
        let q = r.ask(kind);
        r.answer(&q, ConsentChoiceCore::Add);
        let told = format!("{:?}", r.host.expect("a notice", is_notice));
        assert!(
            told.contains("already has an MCP server named witty"),
            "{told}"
        );
        assert_eq!(r.ran(), [check]);
        assert_eq!(r.entry(program).unwrap(), USERS_OWN);
        assert_eq!(r.settings(), None);
        assert_eq!(r.answers.items(), []);
    }
}

/// The user put an entry of their own in the place of Witty's while messages were on.
#[test]
fn turning_off_leaves_an_entry_that_is_the_users_now() {
    let r = rig();
    r.turn_on("codex");
    r.ran();
    r.has_entry("codex", USERS_OWN);
    r.until("the reload", |r| r.answers.items()[0].reloaded);
    r.turn_off("codex");
    r.until("the check", |r| {
        r.vendors().ran.iter().any(|(l, _)| l == CODEX_CHECK)
    });
    r.click("codex");
    r.host.expect("the question once all is off", is_asked);
    assert!(!r.ran().contains(&CODEX_REMOVE.to_owned()));
    assert_eq!(r.entry("codex").unwrap(), USERS_OWN);
}

#[test]
fn a_stale_entry_of_wittys_is_replaced() {
    let r = rig();
    r.has_entry("codex", "/old/witty-server mcp codex");
    r.turn_on("codex");
    r.until("the reload", |r| r.answers.items()[0].reloaded);
    let steps = [
        CODEX_CHECK,
        CODEX_REMOVE,
        CODEX_ADD,
        CODEX_CHECK,
        CODEX_RELOAD,
    ];
    assert_eq!(r.ran(), steps);
    // One that is right already is left as it is.
    let r = rig();
    r.has_entry("codex", "/opt/witty/witty-server mcp codex");
    r.turn_on("codex");
    r.until("the reload", |r| r.answers.items()[0].reloaded);
    assert_eq!(r.ran(), [CODEX_CHECK, CODEX_RELOAD]);
}

/// A check that did not come to its end says nothing about the entry.
#[test]
fn nothing_is_added_when_the_check_does_not_end() {
    let r = rig();
    r.breaks(CODEX_CHECK, "codex did not finish within 30 s");
    let q = r.ask("codex");
    r.answer(&q, ConsentChoiceCore::Add);
    let told = format!("{:?}", r.host.expect("a notice", is_notice));
    assert!(told.contains("did not finish"), "{told}");
    assert_eq!(r.ran(), [CODEX_CHECK]);
}

#[test]
fn a_failed_command_leaves_messages_off() {
    let r = rig();
    r.breaks(CLAUDE_ADD, "claude mcp failed: no");
    let q = r.ask("claude-code");
    r.answer(&q, ConsentChoiceCore::Add);
    let told = format!("{:?}", r.host.expect("a notice", is_notice));
    let words = "Could not turn on messages for Claude Code: claude mcp failed: no";
    assert!(told.contains(words), "{told}");
    assert_eq!((r.settings(), r.answers.items()), (None, vec![]));
}

/// "On" that could not be stored would be off after a restart, with everything still set up.
#[test]
fn an_answer_that_cannot_be_stored_undoes_everything() {
    let r = rig();
    let users = "{\n  \"model\": \"opus\"\n}\n";
    fs::write(&r.fakes.settings, users).unwrap();
    r.answers.fail(1);
    let q = r.ask("claude-code");
    r.answer(&q, ConsentChoiceCore::Add);
    let seen = r.host.collect_until("a notice", is_notice);
    assert!(!seen.iter().any(is_on));
    assert!(notices(&seen)[0].contains("the disk is full"), "{seen:?}");
    assert_eq!(r.entry("claude"), None);
    assert_eq!(r.settings().unwrap(), users);
    assert_ne!(r.answers.state("claude-code"), Some(ConsentState::Added));
}

#[test]
fn off_takes_back_all_that_was_added() {
    let mut r = rig();
    let users = "{\n  \"permissions\": {\n    \"allow\": [\n      \"mcp__witty__list_agents\"\n    ]\n  }\n}\n";
    fs::write(&r.fakes.settings, users).unwrap();
    r.turn_on("claude-code");
    r.ran();
    let (told, go) = r.hold();
    r.turn_off("claude-code");
    // At once, before any command has run.
    let seen = r.host.barrier();
    let off = |e: &AgentEvent| matches!(e, AgentEvent::Messaging { on: false, .. });
    assert!(seen.iter().any(off), "{seen:?}");
    assert_eq!(r.answers.state("claude-code"), Some(ConsentState::Never));
    assert_eq!(told.recv_timeout(WAIT).unwrap(), CLAUDE_CHECK);
    go.send(()).unwrap();
    go.send(()).unwrap();
    r.until("the removal", |r| r.entry("claude").is_none());
    assert_eq!(r.settings().unwrap(), users, "the rule was the user's");
    assert_eq!(r.ran(), [CLAUDE_CHECK, CLAUDE_REMOVE]);
}

#[test]
fn what_is_left_after_off_is_said_with_the_command_that_removes_it() {
    let r = rig();
    r.turn_on("claude-code");
    r.breaks(CLAUDE_REMOVE, "claude mcp failed: busy");
    r.turn_off("claude-code");
    let told = format!("{:?}", r.host.expect("a notice", is_notice));
    assert!(
        told.contains("Messages are off for Claude Code, but"),
        "{told}"
    );
    assert!(
        told.contains(&format!("`{CLAUDE_REMOVE}` removes it")),
        "{told}"
    );
    assert!(
        !r.settings().unwrap().contains("--wait;"),
        "the rest is gone"
    );
    assert_eq!(r.answers.state("claude-code"), Some(ConsentState::Never));
}

/// The user changes their mind while the commands run: nothing of it stays, and the later wish holds.
#[test]
fn off_while_it_is_turned_on_and_on_while_it_is_turned_off() {
    let mut r = rig();
    let q = r.ask("claude-code");
    let (told, go) = r.hold();
    r.answer(&q, ConsentChoiceCore::Add);
    told.recv_timeout(WAIT).unwrap();
    r.turn_off("claude-code");
    r.click("claude-code");
    let seen = r.host.barrier();
    assert!(!seen.iter().any(|e| is_on(e) || is_asked(e)), "{seen:?}");
    for _ in 0..10 {
        go.send(()).unwrap();
    }
    let seen = r.host.collect_until("the question", is_asked);
    assert!(!seen.iter().any(is_on), "{seen:?}");
    assert_eq!((r.entry("claude"), r.settings()), (None, None));
}

#[test]
fn refusing_messages_leaves_activity_hooks_alone() {
    let r = rig_with(&[], MemStore::default());
    r.agent(1, "claude", 1);
    r.host.expect("the hooks' question", is_consent_needed);
    r.host.send(add(id("claude-code")));
    r.until("the hooks", |r| r.settings().is_some());
    let hooks = r.settings();
    let q = r.ask("claude-code");
    r.answer(&q, ConsentChoiceCore::Never);
    r.until("the answer", |r| {
        r.answers.state("claude-code") == Some(ConsentState::Never)
    });
    assert_eq!(r.settings(), hooks);
    assert_eq!(r.hooks.items(), [(id("claude-code"), ConsentState::Added)]);
    assert_eq!(r.ran(), Vec::<String>::new());
}

#[test]
fn refusing_the_activity_hooks_leaves_messages_alone() {
    let mut r = rig_with(&[], MemStore::default());
    r.turn_on("claude-code");
    let messages = r.settings();
    r.agent(1, "claude", 2000);
    r.host.expect("the hooks' question", is_consent_needed);
    r.host.send(AgentCmd::Consent {
        adapter: id("claude-code"),
        choice: ConsentChoiceCore::Never,
    });
    r.host.barrier();
    assert_eq!(r.settings(), messages);
    assert_eq!(r.answers.state("claude-code"), Some(ConsentState::Added));
}

/// The one that the user asked for takes the place of the other, whose Add then does nothing.
#[test]
fn two_questions_for_a_kind_never_wait_at_once() {
    let mut r = rig_with(&[], MemStore::default());
    r.agent(1, "claude", 1);
    r.host.expect("the hooks' question", is_consent_needed);
    let q = r.ask("claude-code");
    r.host.send(add(id("claude-code")));
    // Another agent of the kind does not bring it back while this one waits.
    r.agent(2, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(|e| is_consent_needed(e) || is_asked(e)));
    assert_eq!(r.settings(), None);
    r.answer(&q, ConsentChoiceCore::NotNow);
    r.agent(3, "claude", 1);
    r.host
        .expect("the hooks' question again", is_consent_needed);
}

#[test]
fn the_offer_comes_with_the_second_agent_and_once() {
    let mut r = rig();
    r.agent(1, "claude", 1);
    let seen = r.host.barrier();
    assert!(
        !seen.iter().any(is_asked),
        "one agent has nobody to write to"
    );
    r.agent(2, "codex", 1);
    let q = asked(r.host.expect("the offer", is_asked));
    assert_eq!(
        (q.ask, q.adapter.as_str()),
        (AskedIn::Terminal(t(2)), "codex")
    );
    // Not while that one waits, and the other kind once it is answered.
    r.agent(3, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked));
    r.answer(&q, ConsentChoiceCore::NotNow);
    let next = asked(r.host.expect("the other offer", is_asked));
    assert_eq!(next.adapter, "claude-code");
    r.answer(&next, ConsentChoiceCore::NotNow);
    r.agent(4, "codex", 1);
    r.agent(5, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked), "each kind once");
    // Who clicks is asked all the same.
    r.ask("codex");
}

#[test]
fn no_offer_comes_after_a_never_nor_beside_the_question_about_hooks() {
    let mut r = rig_with(&[("codex", ConsentState::Never)], no_hooks());
    r.agent(1, "codex", 1);
    r.agent(2, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked), "Codex takes no part");
    r.agent(3, "claude", 1);
    let q = asked(r.host.expect("the offer", is_asked));
    assert_eq!(q.adapter, "claude-code");
    r.answer(&q, ConsentChoiceCore::Never);
    r.restart();
    r.agent(1, "claude", 1);
    r.agent(2, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked), "never again");

    let mut r = rig_with(&[], MemStore::default());
    r.agent(1, "claude", 1);
    r.agent(2, "claude", 1);
    let seen = r.host.barrier();
    assert!(seen.iter().any(is_consent_needed));
    assert!(!seen.iter().any(is_asked), "one question at a time");
    r.host.send(AgentCmd::Consent {
        adapter: id("claude-code"),
        choice: ConsentChoiceCore::NotNow,
    });
    r.host.expect("the offer after it", is_asked);
}

/// No window could show it.
#[test]
fn an_offer_that_was_dropped_can_come_again() {
    let mut r = rig();
    r.agent(1, "codex", 1);
    r.agent(2, "codex", 1);
    let q = asked(r.host.expect("the offer", is_asked));
    r.host.send(AgentCmd::MessagesConsentDropped {
        adapter: id("codex"),
        question: q.number,
    });
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked));
    r.answer(&q, ConsentChoiceCore::Add);
    r.agent(3, "codex", 1);
    r.host.expect("the offer again", is_asked);
    assert_eq!(
        r.ran(),
        Vec::<String>::new(),
        "the dropped one allows nothing"
    );
}

#[test]
fn off_is_remembered_after_a_restart() {
    let mut r = rig();
    r.turn_on("claude-code");
    // The disk is full for a while. The user is told once, and it is saved without them.
    r.answers.fail(3);
    r.turn_off("claude-code");
    let told = format!("{:?}", r.host.expect("a notice", is_notice));
    assert!(
        told.contains("Could not save that messages are off"),
        "{told}"
    );
    r.until("the save", |r| {
        r.answers.state("claude-code") == Some(ConsentState::Never)
    });
    let seen = r.host.barrier();
    assert_eq!(notices(&seen), Vec::<&str>::new());
    r.restart();
    r.agent(1, "claude", 1);
    r.agent(2, "claude", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(|e| is_on(e) || is_asked(e)), "{seen:?}");
}

/// The last try is made when the host ends.
#[test]
fn off_is_saved_as_the_host_stops() {
    let dir = tempfile::tempdir().unwrap();
    let answers = MemAnswers::with(&[("codex", ConsentState::Added)]);
    let codex = CodexAdapter::new(Some(dir.path().into()));
    let messaging = HostMessaging {
        consent: Box::new(answers.clone()),
        ..HostMessaging::off()
    };
    let mut cfg = SHORT;
    cfg.save_retry = Duration::from_secs(3600);
    let host = start_messaging(
        vec![Arc::new(codex)],
        messaging,
        procs("bash"),
        cfg,
        &no_hooks(),
    );
    answers.fail(1);
    host.send(AgentCmd::TurnMessagesOff {
        adapter: id("codex"),
    });
    host.expect("a notice", is_notice);
    assert_eq!(answers.state("codex"), Some(ConsentState::Added));
    drop(host);
    assert_eq!(answers.state("codex"), Some(ConsentState::Never));
}

#[test]
fn open_claude_sessions_need_a_restart_and_new_ones_do_not() {
    let mut r = rig();
    r.agent(1, "claude", 999);
    r.turn_on("claude-code");
    let told = format!("{:?}", r.host.expect("a notice", is_notice));
    assert!(
        told.contains("Messages are on for Claude Code. 1 open session needs a restart"),
        "{told}"
    );
    r.agent(2, "claude", 1000);
    let seen = r.host.barrier();
    assert_eq!(restarts(&seen), []);
    // The same after a restart of Witty, but not after one of the machine: its clock began again.
    r.restart();
    r.agent(1, "claude", 999);
    r.agent(2, "claude", 1000);
    let seen = r.host.barrier();
    assert_eq!(restarts(&seen), [(1, true)]);
    r.turn_off("claude-code");
    let seen = r.host.barrier();
    assert_eq!(restarts(&seen), [(1, false)], "nothing to restart for");
    r.until("the removal", |r| r.entry("claude").is_none());
    r.turn_on("claude-code");
    r.procs.set_clock("another boot", 5);
    r.restart();
    r.agent(1, "claude", 3);
    let seen = r.host.barrier();
    assert_eq!(restarts(&seen), []);
}

/// The shared Codex server takes the new configuration to its sessions; one with a server of its own does not hear of
/// it, and none does if that fails.
#[test]
fn a_reload_spares_codex_sessions_the_restart() {
    let alone = || {
        let mut p = process(9002, "codex");
        p.argv.push("--no-daemon".into());
        p
    };
    let r = rig();
    r.agent(1, "codex", 1);
    r.agent_is(2, alone());
    let q = asked(r.host.expect("the offer", is_asked));
    r.answer(&q, ConsentChoiceCore::Add);
    let seen = r.host.collect_until("a notice", is_notice);
    assert_eq!(restarts(&seen), [(2, true)]);

    let r = rig();
    r.breaks(CODEX_RELOAD, "codex ended without an answer");
    r.agent(1, "codex", 1);
    r.turn_on("codex");
    let seen = r.host.collect_until("a notice", is_notice);
    assert_eq!(restarts(&seen), [(1, true)]);
    assert_eq!(
        r.answers.state("codex"),
        Some(ConsentState::Added),
        "on all the same"
    );
}

#[test]
fn a_terminal_that_ended_is_not_asked_about() {
    let mut r = rig();
    r.agent(1, "codex", 1);
    r.host.send(AgentCmd::TerminalEnded {
        terminal: TerminalId::from(1),
    });
    r.agent(2, "codex", 1);
    let seen = r.host.barrier();
    assert!(!seen.iter().any(is_asked));
}
