//! Fakes of the agents' own commands. No real program is ever run.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use witty_agents::{CommandRunner, Talk};
use witty_core::{CommandOutput, shell_line};

pub(super) const EXE: &str = "/opt/witty/witty-server";
pub(super) const CLAUDE_ADD: &str =
    "claude mcp add --scope user witty -- /opt/witty/witty-server mcp claude-code";
pub(super) const CLAUDE_CHECK: &str = "claude mcp get witty";
pub(super) const CLAUDE_REMOVE: &str = "claude mcp remove --scope user witty";
pub(super) const CODEX_ADD: &str = "codex mcp add witty -- /opt/witty/witty-server mcp codex";
pub(super) const CODEX_CHECK: &str = "codex mcp get witty --json";
pub(super) const CODEX_REMOVE: &str = "codex mcp remove witty";
pub(super) const CODEX_RELOAD: &str = "codex app-server proxy";

/// A program of the user's own under Witty's name.
pub(super) const USERS_OWN: &str = "npx witty-mcp";

/// An agent's entry named `witty`.
#[derive(Clone, Debug)]
pub(super) struct Entry {
    /// Its command line.
    pub(super) command: String,
    /// Where Claude Code has it.
    pub(super) scope: &'static str,
    /// Whether Codex uses it.
    pub(super) enabled: bool,
}

pub(super) const USER_SCOPE: &str = "User config (available in all your projects)";
pub(super) const LOCAL_SCOPE: &str = "Local config (private to you in this project)";

impl Entry {
    pub(super) fn new(command: &str) -> Self {
        Self {
            command: command.to_owned(),
            scope: USER_SCOPE,
            enabled: true,
        }
    }
}

/// Both agents' commands, as far as Witty uses them: each has one entry named `witty`, or none. They print the words of
/// claude 2.1.358 and codex-cli 0.180.0.
#[derive(Default)]
pub(super) struct Vendors {
    /// The entry, by the program that has it.
    pub(super) entries: HashMap<String, Entry>,
    /// What ran, in order, with whether Claude's settings had the waiting hook just then.
    pub(super) ran: Vec<(String, bool)>,
    /// The environment of the last command.
    pub(super) env: Vec<(String, String)>,
    /// The commands that do nothing but this, once they ran so many times.
    pub(super) broken: HashMap<String, (usize, Broken)>,
}

/// What a broken command does: it comes to no end, or it ends with this.
pub(super) type Broken = Result<CommandOutput, String>;

/// Why a command comes to no end that makes its thread panic.
pub(super) const PANICS: &str = "a panic of the test's";

pub(super) fn said(code: i32, stdout: &str, stderr: &str) -> CommandOutput {
    CommandOutput {
        code,
        stdout: stdout.to_owned(),
        stderr: stderr.to_owned(),
    }
}

/// What both programs' commands fail with if their configuration cannot be read.
pub(super) fn bad_config(program: &str) -> CommandOutput {
    let words = if program == "claude" {
        "\nClaude configuration file at /p/.claude.json is corrupted: JSON Parse error: Expected '}'\n\n\
         Configuration error in /p/.claude.json: JSON Parse error: Expected '}'\n"
    } else {
        "Error: failed to load bootstrap configuration\n\nCaused by:\n    \
         0: /p/config.toml:1:11: unclosed array, expected `]`\n"
    };
    said(1, "", words)
}

/// What they fail with if they do not know an argument.
pub(super) fn bad_usage() -> CommandOutput {
    said(2, "", "error: unexpected argument '--json' found\n")
}

impl Vendors {
    pub(super) fn claude(&mut self, words: &[&str]) -> CommandOutput {
        let entry = self.entries.get("claude");
        let has = entry.is_some_and(|e| e.scope == USER_SCOPE);
        match words {
            ["add", "--scope", "user", "witty", "--", ..] if has => {
                said(1, "", "MCP server witty already exists in user config\n")
            }
            ["add", "--scope", "user", "witty", "--", command @ ..] => {
                let command = command.join(" ");
                let out = format!(
                    "Added stdio MCP server witty with command: {command} to user config\nFile modified: /p/.claude.json\n"
                );
                self.entries.insert("claude".into(), Entry::new(&command));
                said(0, &out, "")
            }
            ["get", "witty"] => match entry {
                None => said(
                    1,
                    "",
                    "No MCP server named \"witty\". Run `claude mcp add` to add one.\n",
                ),
                Some(e) => {
                    let (program, args) = e.command.split_once(' ').unwrap();
                    let out = format!(
                        "witty:\n  Scope: {}\n  Status: - Not checked (folder not trusted; run `claude` here)\n  \
                         Type: stdio\n  Command: {program}\n  Args: {args}\n\nTo remove this server, run: claude mcp \
                         remove witty -s user\n",
                        e.scope
                    );
                    said(0, &out, "")
                }
            },
            ["remove", "--scope", "user", "witty"] if has => {
                self.entries.remove("claude");
                let out =
                    "Removed MCP server witty from user config\nFile modified: /p/.claude.json\n";
                said(0, out, "")
            }
            ["remove", "--scope", "user", "witty"] => {
                said(1, "", "No MCP server named \"witty\" in user scope\n")
            }
            _ => panic!("not a command of Witty's: claude mcp {words:?}"),
        }
    }

    /// It writes over an entry without a word.
    pub(super) fn codex(&mut self, words: &[&str]) -> CommandOutput {
        match words {
            ["add", "witty", "--", command @ ..] => {
                self.entries
                    .insert("codex".into(), Entry::new(&command.join(" ")));
                said(0, "Added global MCP server 'witty'.\n", "")
            }
            ["get", "witty", "--json"] => match self.entries.get("codex") {
                None => said(1, "", "Error: No MCP server named 'witty' found.\n"),
                Some(e) => {
                    let mut words = e.command.split(' ');
                    let transport = serde_json::json!({
                        "type": "stdio", "command": words.next(), "args": words.collect::<Vec<_>>(), "env": null,
                        "env_vars": [], "cwd": null,
                    });
                    let entry = serde_json::json!({
                        "name": "witty", "enabled": e.enabled, "disabled_reason": null, "transport": transport,
                        "enabled_tools": null, "disabled_tools": null, "startup_timeout_sec": null,
                        "tool_timeout_sec": null,
                    });
                    said(0, &format!("{entry:#}\n"), "")
                }
            },
            ["remove", "witty"] => said(
                0,
                match self.entries.remove("codex") {
                    Some(_) => "Removed global MCP server 'witty'.\n",
                    None => "No MCP server named 'witty' found.\n",
                },
                "",
            ),
            _ => panic!("not a command of Witty's: codex mcp {words:?}"),
        }
    }
}

/// Where each command is told, and where the word comes from.
pub(super) type Gate = (Sender<String>, Receiver<()>);

/// Runs the commands of [`Vendors`]. No real program is ever run.
#[derive(Clone)]
pub(super) struct Fakes {
    pub(super) vendors: Arc<Mutex<Vendors>>,
    pub(super) settings: PathBuf,
    /// Tells each command, and waits for a word before it goes on, once there is someone to give it.
    pub(super) gate: Arc<Mutex<Option<Gate>>>,
    /// The same for the settings write, whose end waits.
    pub(super) write: Arc<Mutex<Option<Gate>>>,
    /// The last look at the file that was written finds nothing of it.
    pub(super) loses: Arc<AtomicBool>,
}

impl Fakes {
    /// Notes a command, once it may go on; what it does instead of its work, if it is broken.
    pub(super) fn note(&self, argv: &[String], env: &[(String, String)]) -> Option<Broken> {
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
        let (good, broken) = v.broken.get_mut(&line)?;
        if *good > 0 {
            *good -= 1;
            return None;
        }
        Some(broken.clone())
    }
}

impl CommandRunner for Fakes {
    fn ask(
        &self,
        argv: &[String],
        env: &[(String, String)],
        _: Duration,
    ) -> Result<CommandOutput, String> {
        if let Some(broken) = self.note(argv, env) {
            assert_ne!(broken, Err(PANICS.to_owned()));
            return broken;
        }
        let words: Vec<&str> = argv.iter().map(String::as_str).collect();
        let mut v = self.vendors.lock().unwrap();
        match words.as_slice() {
            ["claude", "mcp", words @ ..] => Ok(v.claude(words)),
            ["codex", "mcp", words @ ..] => Ok(v.codex(words)),
            _ => panic!("not a command of Witty's: {argv:?}"),
        }
    }

    fn talk(
        &self,
        argv: &[String],
        env: &[(String, String)],
        _: Duration,
        talk: &mut dyn Talk,
    ) -> Result<(), String> {
        if let Some(broken) = self.note(argv, env) {
            return broken.map(drop);
        }
        assert_eq!(shell_line(argv), CODEX_RELOAD);
        assert!(talk.start().starts_with(b"GET / HTTP/1.1\r\n"));
        Ok(())
    }
}

/// Each kind, its program, and its commands.
pub(super) const KINDS: [(&str, &str, [&str; 3]); 2] = [
    (
        "claude-code",
        "claude",
        [CLAUDE_ADD, CLAUDE_CHECK, CLAUDE_REMOVE],
    ),
    ("codex", "codex", [CODEX_ADD, CODEX_CHECK, CODEX_REMOVE]),
];
