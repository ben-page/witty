//! How Codex takes part in messages between agents.

use std::ffi::OsStr;
use std::path::Path;

use serde_json::Value;
use witty_core::{
    AfterSetup, AgentMessaging, AgentSessionId, CallerId, CommandOutput, ForegroundProcess,
    MCP_SERVER_NAME, MessagingSetup, ServerEntry, SetupCommands, SetupEntry,
};

use super::process::local_cli;
use super::{ADAPTER_ID, CodexAdapter, uuid};
use crate::mcp_entry::{McpEntry, mcp_argv, says_none};

/// Starts a session with a server of its own.
const NO_DAEMON: &str = "--no-daemon";
/// The CLI's name on `PATH`.
const PROGRAM: &str = "codex";
/// What its check says without an entry.
const NO_ENTRY: &str = "No MCP server named 'witty' found";
/// The variable that tells Witty's MCP server where Witty runs. Codex gives its MCP servers none of its own environment,
/// so a runtime folder that is not the usual one has to be in the entry.
const RUNTIME_VAR: &str = "XDG_RUNTIME_DIR";
/// What Linux adds to a running executable's path once an update replaced the file.
const DELETED_MARK: &str = " (deleted)";

/// One shared server can run the threads of many terminals, so a call names its thread. `codex queue` (0.149.0 and later)
/// stores a message that the thread takes when it is idle. Its success says only that the message is stored.
impl AgentMessaging for CodexAdapter {
    fn caller(&self) -> CallerId {
        CallerId::Session
    }

    fn waits(&self) -> bool {
        false
    }

    fn wake(
        &self,
        session: &AgentSessionId,
        process: Option<&ForegroundProcess>,
        notice: &str,
    ) -> Option<Vec<String>> {
        uuid(session.as_str()).then(|| {
            vec![
                program(process.and_then(|p| p.exe.as_deref())),
                "queue".to_owned(),
                "--thread".to_owned(),
                session.to_string(),
                "--message".to_owned(),
                notice.to_owned(),
            ]
        })
    }

    fn setup(&self, process: Option<&ForegroundProcess>) -> Option<MessagingSetup> {
        let exe = self.hook_argv.first()?;
        let program = program(process.and_then(|p| p.exe.as_deref()));
        let words = |words: &[&str]| -> Vec<String> {
            let mut argv = vec![program.clone(), "mcp".to_owned()];
            argv.extend(words.iter().map(|w| (*w).to_owned()));
            argv
        };
        let mut add = words(&["add", MCP_SERVER_NAME]);
        if let Some(dir) = &self.runtime_dir {
            add.extend(["--env".to_owned(), format!("{RUNTIME_VAR}={dir}")]);
        }
        add.push("--".to_owned());
        let entry = ServerEntry {
            command: mcp_argv(exe, ADAPTER_ID).to_vec(),
            runtime_dir: self.runtime_dir.clone(),
        };
        add.extend_from_slice(&entry.command);
        Some(MessagingSetup {
            commands: SetupCommands {
                add,
                check: words(&["get", MCP_SERVER_NAME, "--json"]),
                remove: words(&["remove", MCP_SERVER_NAME]),
            },
            entry,
            settings: None,
            after: AfterSetup::ReloadCodex,
        })
    }

    fn setup_entry(&self, output: &CommandOutput) -> SetupEntry {
        if output.code != 0 {
            return if says_none(output, NO_ENTRY) {
                SetupEntry::Absent
            } else {
                SetupEntry::Unclear
            };
        }
        let Ok(entry) = serde_json::from_str::<Value>(&output.stdout) else {
            return SetupEntry::Unclear;
        };
        let Some(transport) = entry.get("transport") else {
            return SetupEntry::Unclear;
        };
        let text = |name: &str| transport.get(name)?.as_str();
        let args = || -> Option<Vec<&str>> {
            let args = transport.get("args")?.as_array()?;
            args.iter().map(Value::as_str).collect()
        };
        let (Some(command), Some(args), Some(exe)) =
            (text("command"), args(), self.hook_argv.first())
        else {
            return SetupEntry::Other;
        };
        match (McpEntry { command, args }).whose(exe, ADAPTER_ID) {
            SetupEntry::Current | SetupEntry::Stale
                if entry.get("enabled").and_then(Value::as_bool) == Some(false) =>
            {
                SetupEntry::SwitchedOff
            }
            SetupEntry::Current if !self.has_our_env(transport) => SetupEntry::Stale,
            whose => whose,
        }
    }

    /// A session on the shared server gets its tools from there. One started with `--no-daemon` read its configuration
    /// for itself.
    fn takes_reload(&self, process: &ForegroundProcess) -> bool {
        local_cli(process) && !process.argv.iter().any(|a| a == NO_DAEMON)
    }

    fn restart(&self, session: Option<&AgentSessionId>) -> Vec<String> {
        let resume = session
            .filter(|s| uuid(s.as_str()))
            .map(|s| ["resume".to_owned(), s.to_string()]);
        [PROGRAM.to_owned()]
            .into_iter()
            .chain(resume.into_iter().flatten())
            .collect()
    }
}

impl CodexAdapter {
    /// Whether an entry's environment is the one that `setup` gives it. A value that Codex hides counts as it.
    fn has_our_env(&self, transport: &Value) -> bool {
        let env = transport.get("env").and_then(Value::as_object);
        let hidden = |v: &str| !v.is_empty() && v.chars().all(|c| c == '*');
        match &self.runtime_dir {
            None => env.is_none_or(serde_json::Map::is_empty),
            Some(dir) => env.is_some_and(|env| {
                let value = env.get(RUNTIME_VAR).and_then(Value::as_str);
                env.len() == 1 && value.is_some_and(|v| v == dir || hidden(v))
            }),
        }
    }
}

/// The CLI that `exe` is, the running agent's executable, so that the same version takes the message. The name on `PATH`
/// for any other: an npm install runs in `node`.
fn program(exe: Option<&str>) -> String {
    exe.map(|exe| exe.strip_suffix(DELETED_MARK).unwrap_or(exe))
        .filter(|exe| {
            let path = Path::new(exe);
            path.is_absolute() && path.file_name() == Some(OsStr::new(PROGRAM))
        })
        .unwrap_or(PROGRAM)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use witty_core::MESSAGE_NOTICE;

    use super::*;

    const EXE: &str = "/opt/witty/witty-server";

    fn adapter() -> CodexAdapter {
        CodexAdapter::new(None).with_hook_command(vec![EXE.into(), "hook".into()])
    }

    fn line(argv: &[String]) -> String {
        argv.join(" ")
    }

    #[test]
    fn the_setup_is_codexs_own_commands_and_no_settings() {
        let setup = adapter().setup(None).unwrap();
        assert_eq!(
            line(&setup.commands.add),
            "codex mcp add witty -- /opt/witty/witty-server mcp codex"
        );
        assert_eq!(line(&setup.commands.check), "codex mcp get witty --json");
        assert_eq!(line(&setup.commands.remove), "codex mcp remove witty");
        assert_eq!(setup.settings, None);
        assert_eq!(setup.after, AfterSetup::ReloadCodex);
        assert_eq!(CodexAdapter::new(None).setup(None), None);
        let running = ForegroundProcess {
            exe: Some("/opt/codex/bin/codex".into()),
            ..ForegroundProcess::default()
        };
        let setup = adapter().setup(Some(&running)).unwrap();
        assert_eq!(setup.commands.remove[0], "/opt/codex/bin/codex");
    }

    /// Codex gives its MCP servers no variable, so without this one the server would look for the usual Witty.
    #[test]
    fn a_runtime_folder_of_its_own_is_in_the_entry() {
        let adapter = adapter().with_runtime_dir(Some("/tmp/a b".into()));
        let setup = adapter.setup(None).unwrap();
        assert_eq!(
            setup.commands.add[2..7],
            ["add", "witty", "--env", "XDG_RUNTIME_DIR=/tmp/a b", "--"]
        );
        for (env, whose) in [
            (r#"{"XDG_RUNTIME_DIR":"/tmp/a b"}"#, SetupEntry::Current),
            (r#"{"XDG_RUNTIME_DIR":"*****"}"#, SetupEntry::Current),
            (r#"{"XDG_RUNTIME_DIR":"/run/user/1"}"#, SetupEntry::Stale),
            ("null", SetupEntry::Stale),
        ] {
            let shown = entry(EXE, r#"["mcp","codex"]"#, env);
            assert_eq!(adapter.setup_entry(&found(&shown)), whose, "{env}");
        }
    }

    /// What `codex mcp get witty --json` prints.
    fn entry(command: &str, args: &str, env: &str) -> String {
        format!(
            r#"{{"name":"witty","enabled":true,"disabled_reason":null,"transport":{{"type":"stdio","command":"{command}",
            "args":{args},"env":{env},"env_vars":[],"cwd":null}},"startup_timeout_sec":null}}"#
        )
    }

    fn found(stdout: &str) -> CommandOutput {
        CommandOutput {
            stdout: stdout.to_owned(),
            ..CommandOutput::default()
        }
    }

    #[test]
    fn only_a_witty_server_for_codex_is_wittys_entry() {
        let ours = r#"["mcp","codex"]"#;
        for (command, args, env, whose) in [
            (EXE, ours, "null", SetupEntry::Current),
            (EXE, ours, "{}", SetupEntry::Current),
            (EXE, ours, r#"{"A":"b"}"#, SetupEntry::Stale),
            ("/old/witty-server", ours, "null", SetupEntry::Stale),
            ("witty-server", ours, "null", SetupEntry::Stale),
            (EXE, r#"["mcp","claude-code"]"#, "null", SetupEntry::Other),
            (EXE, r#"["mcp","codex","-v"]"#, "null", SetupEntry::Other),
            (EXE, r#"["mcp",1]"#, "null", SetupEntry::Other),
            ("npx", ours, "null", SetupEntry::Other),
        ] {
            let shown = entry(command, args, env);
            assert_eq!(adapter().setup_entry(&found(&shown)), whose, "{shown}");
            // Who switched it off did so for a reason.
            let off = shown.replace(r#""enabled":true"#, r#""enabled":false"#);
            let ours = matches!(whose, SetupEntry::Current | SetupEntry::Stale);
            let whose = if ours { SetupEntry::SwitchedOff } else { whose };
            assert_eq!(adapter().setup_entry(&found(&off)), whose, "{off}");
        }
        let http = r#"{"name":"witty","transport":{"type":"streamable_http","url":"https://example.com"}}"#;
        assert_eq!(adapter().setup_entry(&found(http)), SetupEntry::Other);
        assert_eq!(
            adapter().setup_entry(&found("not json")),
            SetupEntry::Unclear
        );
    }

    /// A warning on standard error is no part of the answer.
    #[test]
    fn a_warning_beside_the_entry_does_not_matter() {
        let mut shown = found(&entry(EXE, r#"["mcp","codex"]"#, "null"));
        shown.stderr = "WARNING: an old key in config.toml\n".to_owned();
        assert_eq!(adapter().setup_entry(&shown), SetupEntry::Current);
    }

    /// A broken configuration fails with the same code as a missing entry, and `add` would write over what it hides.
    #[test]
    fn only_codexs_own_words_say_that_there_is_no_entry() {
        let none = "Error: No MCP server named 'witty' found.\n";
        let broken = "Error: failed to load bootstrap configuration\n\nCaused by:\n    \
            0: /p/config.toml:1:11: unclosed array, expected `]`\n";
        let usage = "error: unexpected argument '--json' found\n";
        for (code, stderr, entry) in [
            (1, none, SetupEntry::Absent),
            (2, none, SetupEntry::Unclear),
            (1, broken, SetupEntry::Unclear),
            (2, usage, SetupEntry::Unclear),
            (1, "", SetupEntry::Unclear),
            (1, "Error: witty is not configured\n", SetupEntry::Unclear),
        ] {
            let said = CommandOutput {
                code,
                stdout: String::new(),
                stderr: stderr.to_owned(),
            };
            assert_eq!(adapter().setup_entry(&said), entry, "{said:?}");
        }
    }

    #[test]
    fn a_reload_reaches_the_sessions_of_the_shared_server() {
        let runs = |argv: &[&str]| {
            adapter().takes_reload(&ForegroundProcess {
                name: "codex".into(),
                argv: argv.iter().map(|a| (*a).to_owned()).collect(),
                exe: Some("/opt/codex/bin/codex".into()),
                ..ForegroundProcess::default()
            })
        };
        assert!(runs(&["codex"]));
        assert!(runs(&["codex", "resume", THREAD]));
        assert!(!runs(&["codex", "--no-daemon"]));
        assert!(!runs(&["codex", "exec", "x"]));
    }

    #[test]
    fn a_restart_goes_on_with_the_session() {
        let restart = |id: &str| line(&adapter().restart(AgentSessionId::new(id).ok().as_ref()));
        assert_eq!(restart(THREAD), format!("codex resume {THREAD}"));
        assert_eq!(restart("--last"), "codex");
        assert_eq!(line(&adapter().restart(None)), "codex");
    }

    const THREAD: &str = "01234567-89ab-7def-8012-3456789abcde";

    fn wake(session: &str, exe: Option<&str>) -> Option<Vec<String>> {
        let p = ForegroundProcess {
            exe: exe.map(str::to_owned),
            ..ForegroundProcess::default()
        };
        let session = AgentSessionId::new(session).unwrap();
        CodexAdapter::new(None).wake(&session, Some(&p), MESSAGE_NOTICE)
    }

    #[test]
    fn the_notice_is_queued_for_the_thread() {
        assert_eq!(
            wake(THREAD, Some("/opt/codex/bin/codex")).unwrap(),
            [
                "/opt/codex/bin/codex",
                "queue",
                "--thread",
                THREAD,
                "--message",
                MESSAGE_NOTICE
            ]
        );
    }

    #[test]
    fn only_a_uuid_is_a_thread() {
        for id in ["s-1", "--last", "01234567-89ab-7def-8012-3456789abcdeX"] {
            assert_eq!(wake(id, None), None, "{id}");
        }
    }

    /// An npm install runs in `node`, and an update leaves the running file deleted.
    #[test]
    fn the_program_is_the_running_codex_or_the_one_on_the_path() {
        for (exe, program) in [
            (Some("/opt/codex/bin/codex"), "/opt/codex/bin/codex"),
            (
                Some("/opt/codex/bin/codex (deleted)"),
                "/opt/codex/bin/codex",
            ),
            (Some("/usr/bin/node"), "codex"),
            (Some("bin/codex"), "codex"),
            (None, "codex"),
        ] {
            assert_eq!(wake(THREAD, exe).unwrap()[0], program, "{exe:?}");
        }
    }
}
