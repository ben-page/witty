//! Witty's MCP server as an agent's configuration names it.

use std::ffi::OsStr;
use std::path::Path;

use witty_core::SetupEntry;

/// The subcommand of `witty-server` that is the MCP server.
const MCP: &str = "mcp";
/// The server's program, wherever it is installed.
const PROGRAM: &str = "witty-server";

/// The command of the MCP server for `adapter`, run by the server executable `exe`.
pub(crate) fn mcp_argv(exe: &str, adapter: &str) -> [String; 3] {
    [exe.to_owned(), MCP.to_owned(), adapter.to_owned()]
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
        let is_server =
            self.command == exe || Path::new(self.command).file_name() == Some(OsStr::new(PROGRAM));
        if !is_server || self.args != [MCP, adapter] {
            SetupEntry::Other
        } else if self.command == exe {
            SetupEntry::Current
        } else {
            SetupEntry::Stale
        }
    }
}
