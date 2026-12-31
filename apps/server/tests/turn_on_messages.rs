//! Turning messages between agents on and off end to end (ADR-0022): a real server that runs the agents' own commands,
//! with fakes for the agents.
//!
//! The commands change an agent's configuration, so no real agent may be found here. The server gets nothing of this
//! process's environment: every variable is one of the sandbox's, and `PATH` is a folder that holds only the fakes.
#![allow(clippy::expect_used)]

mod support;

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

use support::keeper::{LIVENESS, Window, leaves, poll, use_sh};
use support::{runtime_dir, server_command};
use witty_platform::{connect_at, peer_pid};
use witty_protocol::{
    ClientMsg, ConsentChoice, ConsentKindView, ConsentView, KindView, MessagesStateView, ServerMsg,
    TerminalId, WireText,
};

const SERVER: &str = env!("CARGO_BIN_EXE_witty-server");
const CLAUDE: &str = "claude-code";
const CODEX: &str = "codex";

/// What both fakes do: note each command with where it would have changed something, and run a session until its
/// terminal's next line. There is no program on `PATH` to do more with.
const NOTE: &str = r#"
note() {
    { printf '%s' "${0##*/}"; for a; do printf ' %s' "$a"; done; echo; } >> "$HOME/commands"
    echo "$HOME $CLAUDE_CONFIG_DIR $CODEX_HOME $PATH $PWD" >> "$HOME/places"
}
if [ $# = 0 ] || [ "$1" = resume ]; then read -r line; exit; fi
note "$@"
# Holds a command once it did its work, if the test says so.
held() { [ ! -p "$HOME/hold-$1" ] || { : > "$HOME/held"; read -r line < "$HOME/hold-$1"; }; }
"#;

/// Keeps the one entry in a file, as `claude mcp` keeps it in its configuration, and prints the words of claude 2.1.358.
const FAKE_CLAUDE: &str = r#"
entry="$CLAUDE_CONFIG_DIR/entry"
modified="File modified: $CLAUDE_CONFIG_DIR/.claude.json"
shift
case "$1" in
add) [ -s "$entry" ] && { echo 'MCP server witty already exists in user config' >&2; exit 1; }
    printf '%s\n' "$6" > "$entry"
    printf 'Added stdio MCP server witty with command: %s %s %s to user config\n%s\n' "$6" "$7" "$8" "$modified"
    held add ;;
get) [ -s "$entry" ] || { echo 'No MCP server named "witty". Run `claude mcp add` to add one.' >&2; exit 1; }
    read -r exe < "$entry"
    echo 'witty:'
    echo '  Scope: User config (available in all your projects)'
    echo '  Status: - Not checked (folder not trusted; run `claude` here)'
    echo '  Type: stdio'
    echo "  Command: $exe"
    echo '  Args: mcp claude-code'
    echo
    echo 'To remove this server, run: claude mcp remove witty -s user' ;;
remove) [ -s "$entry" ] || { echo 'No MCP server named "witty" in user scope' >&2; exit 1; }
    : > "$entry"
    printf 'Removed MCP server witty from user config\n%s\n' "$modified" ;;
*) exit 2 ;;
esac
"#;

/// The same for `codex mcp` (0.180.0), whose entry has the runtime folder too. Its shared server does not run, so nothing
/// tells it to read its configuration again.
const FAKE_CODEX: &str = r#"
entry="$CODEX_HOME/entry"
case "$1 $2" in
"mcp add") printf '%s\n%s\n' "$7" "${5#*=}" > "$entry"
    echo "Added global MCP server 'witty'." ;;
"mcp get") [ -s "$entry" ] || { echo "Error: No MCP server named 'witty' found." >&2; exit 1; }
    { read -r exe; read -r dir; } < "$entry"
    echo 'WARNING: a warning of the test' >&2
    printf '{\n  "name": "witty",\n  "enabled": true,\n  "disabled_reason": null,\n'
    printf '  "transport": {\n    "type": "stdio",\n    "command": "%s",\n    "args": ["mcp", "codex"],\n' "$exe"
    printf '    "env": {"XDG_RUNTIME_DIR": "%s"},\n    "env_vars": [],\n    "cwd": null\n  },\n' "$dir"
    printf '  "enabled_tools": null,\n  "startup_timeout_sec": null\n}\n' ;;
"mcp remove") [ -s "$entry" ] && echo "Removed global MCP server 'witty'." || echo "No MCP server named 'witty' found."
    : > "$entry" ;;
*) echo "error: unrecognized subcommand '$1'" >&2; exit 2 ;;
esac
"#;

/// The user's own settings, with a hook and a rule beside where Witty's go.
const USERS_SETTINGS: &str = r#"{
  "model": "opus",
  "permissions": {
    "allow": [
      "Bash(ls:*)",
      "mcp__witty__list_agents"
    ],
    "deny": [
      "WebFetch"
    ]
  },
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "notify-send done"
          }
        ]
      }
    ]
  }
}
"#;

/// A process this test started, killed and reaped on drop.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A sandbox with the fakes, the user's folders and a server on them.
struct Rig {
    tmp: PathBuf,
    runtime: PathBuf,
    fakes: PathBuf,
    window: Window,
    kinds: Vec<KindView>,
    states: HashMap<TerminalId, MessagesStateView>,
    questions: Vec<ConsentView>,
    notices: Vec<String>,
    server: Started,
}

/// The server's command: nothing from this process's environment, and no way to an agent that is not a fake.
fn sandboxed(tmp: &Path, runtime: &Path, fakes: &Path) -> Command {
    let mut cmd = server_command(tmp, runtime);
    let set: Vec<(OsString, OsString)> = cmd
        .get_envs()
        .filter_map(|(k, v)| Some((k.to_owned(), v?.to_owned())))
        .collect();
    cmd.env_clear()
        .envs(set)
        .env("CLAUDE_CONFIG_DIR", tmp.join("claude"))
        .env("CODEX_HOME", tmp.join("codex"))
        .env("PATH", fakes);
    assert_only_fakes(&cmd, tmp, fakes);
    cmd
}

/// Fails unless each folder the server knows is in the sandbox and its `PATH` finds the fakes and nothing else.
fn assert_only_fakes(cmd: &Command, tmp: &Path, fakes: &Path) {
    let set: BTreeMap<_, _> = cmd
        .get_envs()
        .filter_map(|(k, v)| Some((k.to_str()?, v?)))
        .collect();
    for folder in [
        "HOME",
        "CLAUDE_CONFIG_DIR",
        "CODEX_HOME",
        "XDG_CONFIG_HOME",
        "XDG_RUNTIME_DIR",
        "XDG_STATE_HOME",
    ] {
        let path = Path::new(set.get(folder).expect(folder));
        assert!(path.starts_with(tmp), "{folder} is {}", path.display());
    }
    assert_eq!(set.get("PATH"), Some(&fakes.as_os_str()));
    let mut found: Vec<_> = std::fs::read_dir(fakes)
        .expect("the fakes' folder")
        .map(|e| e.expect("an entry"))
        .map(|e| {
            let is_file = e.file_type().expect("its type").is_file();
            assert!(is_file, "{} leads elsewhere", e.path().display());
            e.file_name()
        })
        .collect();
    found.sort();
    assert_eq!(found, ["claude", "codex"]);
    let known = ["SHELL", "WITTY_TRAY", "WITTY_TEST_PATIENCE_MS", "PATH"];
    for name in set.keys() {
        let ours = known.contains(name) || name.starts_with("XDG_") || name.ends_with("HOME");
        assert!(ours || *name == "CLAUDE_CONFIG_DIR", "{name} is passed on");
    }
}

fn fake(dir: &Path, name: &str, body: &str) {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{NOTE}{body}")).expect("write the fake");
    let mode = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(&path, mode).expect("chmod the fake");
}

impl Rig {
    fn start(tmp: &Path) -> (Self, TerminalId) {
        let runtime = runtime_dir(tmp, "run");
        use_sh(tmp);
        let fakes = tmp.join("fakes");
        for dir in ["fakes", "claude", "codex"] {
            std::fs::create_dir(tmp.join(dir)).expect("a folder of the sandbox");
        }
        fake(&fakes, "claude", FAKE_CLAUDE);
        fake(&fakes, "codex", FAKE_CODEX);
        std::fs::write(tmp.join("claude/settings.json"), USERS_SETTINGS).expect("settings");
        Self::serve(tmp, runtime, fakes)
    }

    /// Starts a server on the sandbox as it is, with a window.
    fn serve(tmp: &Path, runtime: PathBuf, fakes: PathBuf) -> (Self, TerminalId) {
        let mut cmd = sandboxed(tmp, &runtime, &fakes);
        let server = cmd.arg("--foreground").stderr(Stdio::null()).spawn();
        let server = Started(server.expect("start witty-server"));
        let socket = runtime.join("witty").join("server.sock");
        // This one: right after a kill the old server's socket can still answer (see `state_lock`'s tests).
        let own = Some(server.0.id());
        let stream = poll("the server answers", || {
            connect_at(&socket).ok().filter(|s| peer_pid(s) == own)
        });
        let mut window = Window::attach(stream);
        let first = leaves(&window.workspace(|w| !w.tabs.is_empty()), 0)[0];
        window.send(&ClientMsg::SubscribeMessages { on: true });
        let rig = Self {
            tmp: tmp.to_owned(),
            runtime,
            fakes,
            window,
            kinds: Vec::new(),
            states: HashMap::new(),
            questions: Vec::new(),
            notices: Vec::new(),
            server,
        };
        (rig, first)
    }

    /// Takes what the server sends until `find` gives a value. The question about activity hooks is refused, and an
    /// offer that comes by itself waits.
    fn until<T>(&mut self, what: &str, find: impl Fn(&Self) -> Option<T>) -> T {
        let deadline = Instant::now() + LIVENESS;
        loop {
            if let Some(found) = find(self) {
                return found;
            }
            let msg = self.window.next(deadline).unwrap_or_else(|e| {
                let (states, notices) = (&self.states, &self.notices);
                panic!(
                    "{what}: {e}; {states:?} {notices:?} {}",
                    self.read("commands")
                )
            });
            match msg {
                ServerMsg::Workspace(w) => {
                    let agents = w.terminals.iter();
                    self.states = agents
                        .filter_map(|t| Some((t.id, t.agent.as_ref()?.messages.state.clone())))
                        .collect();
                }
                ServerMsg::AgentMessages { kinds, .. } => self.kinds = kinds.into_vec(),
                ServerMsg::ConsentRequest(v) if v.kind == ConsentKindView::Activity => {
                    self.answer(&v, ConsentChoice::Never);
                }
                ServerMsg::ConsentRequest(v) => self.questions.push(v),
                ServerMsg::ConsentWithdrawn { adapter, about } => self
                    .questions
                    .retain(|q| q.adapter != adapter || q.about() != about),
                ServerMsg::Notice { text, .. } => self.notices.push(text.to_string()),
                _ => {}
            }
        }
    }

    fn answer(&self, v: &ConsentView, choice: ConsentChoice) {
        self.window.send(&ClientMsg::Consent {
            adapter: v.adapter.clone(),
            about: v.about(),
            choice,
        });
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.tmp.join(file)).unwrap_or_default()
    }

    /// Turns messages for `adapter` on or off as the switch on the Messages page does.
    fn switch(&self, adapter: &str, on: bool) {
        let adapter = WireText::cut(adapter);
        self.window
            .send(&ClientMsg::SetAgentMessages { adapter, on });
    }

    fn until_kind(&mut self, adapter: &str, on: bool) {
        self.until(&format!("{adapter} is {on}"), |rig| {
            let is = |k: &KindView| k.adapter.as_str() == adapter && k.on == on;
            rig.kinds.iter().any(is).then_some(())
        });
    }

    /// Asks for messages for `adapter` with the switch, and gives the question that comes.
    fn asked(&mut self, adapter: &str) -> ConsentView {
        self.questions.clear();
        // The offer, if there was one, has a number that is lower.
        self.switch(adapter, true);
        self.until("a question", |rig| {
            let of = |q: &&ConsentView| q.adapter.as_str() == adapter;
            rig.questions.iter().find(of).cloned()
        })
    }

    /// Has the shell in `term` start a session of the fake `claude`.
    fn run_claude(&mut self, term: TerminalId) {
        let line = format!("'{}'\r", self.fakes.join("claude").display());
        self.run_agent(term, "claude", &line);
    }

    /// Has the shell in `term` start a Codex as npm installs it: a `node`, here a shell, that runs `codex.js`. A script
    /// named `codex` would be a shell to the server, which tells Codex by its executable.
    fn run_codex(&mut self, term: TerminalId) {
        let node = self.tmp.join("node");
        let launcher = self.tmp.join("node_modules/@openai/codex/bin/codex.js");
        if !node.exists() {
            std::fs::copy("/bin/sh", &node).expect("a copy of the shell");
            std::fs::create_dir_all(launcher.parent().expect("a folder")).expect("npm's folders");
            std::fs::write(&launcher, "read -r line\n").expect("the launcher");
        }
        let line = format!("'{}' '{}'\r", node.display(), launcher.display());
        self.run_agent(term, "codex", &line);
    }

    fn run_agent(&mut self, term: TerminalId, name: &str, line: &str) {
        self.window.type_text(term, line);
        self.until(&format!("{name} is seen"), |rig| {
            rig.states.contains_key(&term).then_some(())
        });
    }

    fn new_tab(&mut self, tabs: usize) -> TerminalId {
        self.window.send(&ClientMsg::NewTab { cwd_from: None });
        leaves(&self.window.workspace(|w| w.tabs.len() == tabs), tabs - 1)[0]
    }

    /// The commands run since they were read last.
    fn commands(&self) -> Vec<String> {
        let ran = self.read("commands").lines().map(str::to_owned).collect();
        std::fs::write(self.tmp.join("commands"), "").expect("forget the commands");
        ran
    }
}

fn needs_restart(state: &MessagesStateView, wanted: &str) -> bool {
    matches!(state, MessagesStateView::NeedsRestart { command, other_tab: false } if command.as_str() == wanted)
}

/// The user turns messages on for Claude Code with an agent open, starts a second one, and turns them off again.
#[test]
fn claude_code_is_turned_on_and_off_again() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut rig, old) = Rig::start(tmp.path());
    let new = rig.new_tab(2);
    rig.run_claude(old);
    let settings = rig.tmp.join("claude/settings.json");

    let question = rig.asked(CLAUDE);
    let ConsentKindView::Messages { command, .. } = &question.kind else {
        panic!("{question:?}")
    };
    let add = format!("claude mcp add --scope user witty -- {SERVER} mcp claude-code");
    let folder = format!("CLAUDE_CONFIG_DIR={} ", rig.tmp.join("claude").display());
    assert_eq!(command.as_str(), folder + &add);
    assert_eq!(Path::new(question.path.as_str()), settings);
    // Nothing happened before the answer.
    assert_eq!(rig.commands(), [] as [String; 0]);
    assert_eq!(rig.read("claude/settings.json"), USERS_SETTINGS);

    rig.answer(&question, ConsentChoice::Add);
    rig.until_kind(CLAUDE, true);
    let check = "claude mcp get witty";
    assert_eq!(rig.commands(), [check, &add, check]);
    let written: serde_json::Value =
        serde_json::from_str(&rig.read("claude/settings.json")).expect("JSON");
    let added: serde_json::Value = serde_json::from_str(&question.addition).expect("JSON");
    for event in ["SessionStart", "Stop"] {
        let ours = added["hooks"][event].as_array().expect("our hooks");
        let all = written["hooks"][event].as_array().expect("hooks");
        assert!(ours.iter().all(|h| all.contains(h)), "{event}: {written}");
    }
    assert_eq!(
        written["hooks"]["Stop"][0]["hooks"][0]["command"],
        "notify-send done"
    );
    let allowed = written["permissions"]["allow"].as_array().expect("rules");
    for tool in [
        "list_agents",
        "send_message",
        "reply_to_message",
        "read_messages",
    ] {
        let rule = format!("mcp__witty__{tool}");
        let times = allowed.iter().filter(|r| **r == rule).count();
        assert_eq!(times, 1, "{rule}: {allowed:?}");
    }

    // The session that was open does not have them, and one started now does.
    rig.until("the old session", |rig| {
        needs_restart(rig.states.get(&old)?, "claude").then_some(())
    });
    rig.run_claude(new);
    rig.until("the new session", |rig| {
        (rig.states.get(&new)? == &MessagesStateView::On).then_some(())
    });

    rig.switch(CLAUDE, false);
    rig.until_kind(CLAUDE, false);
    let remove = "claude mcp remove --scope user witty";
    poll("the entry is removed", || {
        rig.read("commands").contains(remove).then_some(())
    });
    assert_eq!(rig.commands(), [check, remove]);
    poll("the settings are the user's again", || {
        (rig.read("claude/settings.json") == USERS_SETTINGS).then_some(())
    });
    assert_eq!(rig.read("claude/entry"), "");
    let place = format!(
        "{} {} {} {} /",
        rig.tmp.display(),
        rig.tmp.join("claude").display(),
        rig.tmp.join("codex").display(),
        rig.fakes.display()
    );
    assert!(rig.read("places").lines().all(|l| l == place));
}

/// The server is killed right after the agent's command added the entry. The next one takes that away, and says so to the
/// first window.
#[test]
fn a_change_that_a_kill_cut_short_is_undone_at_the_next_start() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut rig, _) = Rig::start(tmp.path());
    let hold = rig.tmp.join("hold-add");
    let made = Command::new("mkfifo").arg(&hold).status();
    assert!(made.expect("mkfifo").success());
    let question = rig.asked(CLAUDE);
    rig.answer(&question, ConsentChoice::Add);
    poll("the entry is added", || {
        rig.tmp.join("held").exists().then_some(())
    });
    assert_eq!(rig.read("claude/entry"), format!("{SERVER}\n"));
    rig.server.0.kill().expect("kill the server");
    rig.server.0.wait().expect("reap the server");
    // The command ends when the test lets it.
    std::fs::write(&hold, "go on\n").expect("let the command go");
    std::fs::remove_file(&hold).expect("remove the pipe");
    rig.commands();

    let (tmp, runtime, fakes) = (rig.tmp.clone(), rig.runtime.clone(), rig.fakes.clone());
    drop(rig);
    let (mut rig, _) = Rig::serve(&tmp, runtime, fakes);
    let told = rig.until("a notice", |rig| {
        let of = |n: &&String| n.contains("Claude Code's configuration");
        rig.notices.iter().find(of).cloned()
    });
    assert!(told.contains("did not finish"), "{told}");
    assert!(told.contains("Witty removed what it found of it"), "{told}");
    let ran = [
        "claude mcp get witty",
        "claude mcp remove --scope user witty",
    ];
    assert_eq!(rig.commands(), ran);
    assert_eq!(rig.read("claude/entry"), "");
    assert_eq!(rig.read("claude/settings.json"), USERS_SETTINGS);
    rig.until_kind(CLAUDE, false);
}

/// Codex has no settings to change, and its entry names the runtime folder, for this server's is not the usual one.
#[test]
fn codex_is_turned_on_and_off_again() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let (mut rig, old) = Rig::start(tmp.path());
    let new = rig.new_tab(2);
    rig.run_codex(old);

    let question = rig.asked(CODEX);
    let ConsentKindView::Messages { command, .. } = &question.kind else {
        panic!("{question:?}")
    };
    let add = format!(
        "codex mcp add witty --env XDG_RUNTIME_DIR={} -- {SERVER} mcp codex",
        rig.runtime.display()
    );
    assert!(command.as_str().ends_with(&add), "{command:?}");
    assert_eq!(
        (question.path.as_str(), question.addition.as_str()),
        ("", "")
    );
    rig.answer(&question, ConsentChoice::Add);
    rig.until_kind(CODEX, true);
    rig.until("the old session", |rig| {
        needs_restart(rig.states.get(&old)?, "codex").then_some(())
    });
    let check = "codex mcp get witty --json";
    let ran = rig.commands();
    assert_eq!(ran, [check, &add, check, "codex app-server proxy"]);
    rig.run_codex(new);
    // Its session is not known, which is all that is missing.
    rig.until("the new session", |rig| {
        matches!(rig.states.get(&new)?, MessagesStateView::NotYet { .. }).then_some(())
    });

    rig.switch(CODEX, false);
    rig.until_kind(CODEX, false);
    poll("the entry is removed", || {
        rig.read("commands")
            .contains("codex mcp remove witty")
            .then_some(())
    });
    assert_eq!(rig.commands(), [check, "codex mcp remove witty"]);
    assert_eq!(rig.read("codex/entry"), "");
    assert_eq!(rig.read("claude/settings.json"), USERS_SETTINGS);
}

/// The rig itself: a program of the user's on `PATH`, or a folder outside the sandbox, fails the test before a server
/// starts.
#[test]
fn a_way_out_of_the_sandbox_is_found() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let tmp = tmp.path();
    let fakes = tmp.join("fakes");
    std::fs::create_dir(&fakes).expect("the fakes' folder");
    fake(&fakes, "claude", FAKE_CLAUDE);
    fake(&fakes, "codex", FAKE_CODEX);
    let runtime = tmp.join("run");
    sandboxed(tmp, &runtime, &fakes);
    let caught = |change: &dyn Fn(&mut Command)| {
        let mut cmd = sandboxed(tmp, &runtime, &fakes);
        change(&mut cmd);
        let check = AssertUnwindSafe(|| assert_only_fakes(&cmd, tmp, &fakes));
        catch_unwind(check).is_err()
    };
    assert!(caught(&|cmd| {
        cmd.env("PATH", format!("{}:/usr/bin", fakes.display()));
    }));
    assert!(caught(&|cmd| {
        cmd.env("CLAUDE_CONFIG_DIR", "/home/user/.claude");
    }));
    assert!(caught(&|cmd| {
        cmd.env_remove("CODEX_HOME");
    }));
    std::os::unix::fs::symlink("/bin/sh", fakes.join("node")).expect("a link");
    let link = AssertUnwindSafe(|| sandboxed(tmp, &runtime, &fakes));
    assert!(catch_unwind(link).is_err());
}
