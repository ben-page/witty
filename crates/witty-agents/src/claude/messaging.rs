//! How Claude Code takes part in messages between agents, and what turning them on changes.

mod settings;
#[cfg(test)]
mod tests;

use witty_core::{
    AfterSetup, AgentMessaging, AgentSessionId, CallerId, CommandOutput, ForegroundProcess,
    GlobalIntegration, MCP_SERVER_NAME, MessagingSettings, MessagingSetup, ServerEntry,
    SetupCommands, SetupEntry,
};

use super::{CLAUDE_CODE_ID, ClaudeCodeAdapter, is_safe_session_id};
use crate::mcp_entry::{McpEntry, mcp_argv, says_none};

/// The CLI's name on `PATH`. A running one can be a single version's file, which an update removes.
const PROGRAM: &str = "claude";
/// What its check says without an entry.
const NO_ENTRY: &str = "No MCP server named \"witty\"";
/// The scope of an entry for all of the user's projects, as its check names it.
const USER_SCOPE: &str = "User config";

/// Every Claude Code is one process in one terminal, and its hooks can wait: one that ends with a notice wakes it.
impl AgentMessaging for ClaudeCodeAdapter {
    fn caller(&self) -> CallerId {
        CallerId::Terminal
    }

    fn waits(&self) -> bool {
        true
    }

    fn wake(
        &self,
        _session: &AgentSessionId,
        _process: Option<&ForegroundProcess>,
        _notice: &str,
    ) -> Option<Vec<String>> {
        None
    }

    fn setup(&self, _process: Option<&ForegroundProcess>) -> Option<MessagingSetup> {
        let exe = self.hook_argv.first()?;
        let path = self.config.config_dir.join("settings.json");
        let words = |words: &[&str]| -> Vec<String> {
            [&[PROGRAM, "mcp"], words]
                .concat()
                .iter()
                .map(|w| (*w).to_owned())
                .collect()
        };
        let mut add = words(&["add", "--scope", "user", MCP_SERVER_NAME, "--"]);
        let entry = ServerEntry {
            command: mcp_argv(exe, CLAUDE_CODE_ID).to_vec(),
            runtime_dir: None,
        };
        add.extend_from_slice(&entry.command);
        Some(MessagingSetup {
            commands: SetupCommands {
                add,
                check: words(&["get", MCP_SERVER_NAME]),
                remove: words(&["remove", "--scope", "user", MCP_SERVER_NAME]),
            },
            entry,
            settings: Some(GlobalIntegration {
                path: path.to_str()?.to_owned(),
                addition: settings::addition(&self.hook_argv)?,
                summary:
                    "Witty adds a hook that waits for messages, and permission for its four message tools."
                        .to_owned(),
            }),
            after: AfterSetup::Nothing,
        })
    }

    /// `claude mcp get` prints a list for people to read, with a line for the scope, one for the command and one for its
    /// arguments. It answers for the folder it runs in: an entry there hides the one for all of the user's projects,
    /// which is the one that the commands change.
    fn setup_entry(&self, output: &CommandOutput) -> SetupEntry {
        if output.code != 0 {
            return if says_none(output, NO_ENTRY) {
                SetupEntry::Absent
            } else {
                SetupEntry::Unclear
            };
        }
        let one = |label: &str| {
            let mut found = output
                .stdout
                .lines()
                .filter_map(|l| l.trim().strip_prefix(label)?.strip_prefix(':'));
            let value = found.next()?.trim();
            found.next().is_none().then_some(value)
        };
        match one("Scope") {
            None => return SetupEntry::Unclear,
            Some(scope) if !scope.starts_with(USER_SCOPE) => return SetupEntry::Hidden,
            Some(_) => {}
        }
        let (Some(command), Some(args), Some(exe)) =
            (one("Command"), one("Args"), self.hook_argv.first())
        else {
            return SetupEntry::Other;
        };
        McpEntry {
            command,
            args: args.split_whitespace().collect(),
        }
        .whose(exe, CLAUDE_CODE_ID)
    }

    fn settings(&self) -> Option<&dyn MessagingSettings> {
        (!self.hook_argv.is_empty()).then_some(self)
    }

    fn restart(&self, session: Option<&AgentSessionId>) -> Vec<String> {
        let resume = session
            .filter(|s| is_safe_session_id(s.as_str()))
            .map(|s| format!("--resume={s}"));
        [PROGRAM.to_owned()].into_iter().chain(resume).collect()
    }
}
