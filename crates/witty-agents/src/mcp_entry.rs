//! Witty's MCP server as an agent's configuration names it.

use std::ffi::OsStr;
use std::path::Path;

use witty_core::{CommandOutput, SetupEntry};

/// The subcommand of `witty-server` that is the MCP server.
const MCP: &str = "mcp";
/// The server's program, wherever it is installed.
const PROGRAM: &str = "witty-server";

/// The command of the MCP server for `adapter`, run by the server executable `exe`.
pub(crate) fn mcp_argv(exe: &str, adapter: &str) -> [String; 3] {
    [exe.to_owned(), MCP.to_owned(), adapter.to_owned()]
}

/// Whether a process with the command line `argv` is Witty's MCP server for `adapter`, this build's or another's.
pub(crate) fn is_server(argv: &[String], adapter: &str) -> bool {
    argv.split_first()
        .is_some_and(|(command, args)| has_our_name(command) && args == [MCP, adapter])
}

fn has_our_name(command: &str) -> bool {
    Path::new(command).file_name() == Some(OsStr::new(PROGRAM))
}

/// Whether a check that ended with `output` said that there is no entry, with an error that begins with `words`. A
/// configuration that cannot be read fails with the same code, so nothing but the words tells.
pub(crate) fn says_none(output: &CommandOutput, words: &str) -> bool {
    let line = |l: &str| {
        let l = l.trim_start();
        l.strip_prefix("Error: ").unwrap_or(l).starts_with(words)
    };
    output.code == 1 && output.stderr.lines().any(line)
}

/// An entry of an agent's configuration, as the agent prints it.
pub(crate) struct McpEntry<'a> {
    pub(crate) command: &'a str,
    pub(crate) args: Vec<&'a str>,
}

impl McpEntry<'_> {
    /// Whose it is: Witty's own runs a `witty-server` with exactly the arguments of [`mcp_argv`], and the current one
    /// runs `exe`.
    pub(crate) fn whose(&self, exe: &str, adapter: &str) -> SetupEntry {
        let is_server = self.command == exe || has_our_name(self.command);
        if !is_server || self.args != [MCP, adapter] {
            SetupEntry::Other
        } else if self.command == exe {
            SetupEntry::Current
        } else {
            SetupEntry::Stale
        }
    }
}
