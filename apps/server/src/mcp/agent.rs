//! Which agent the MCP server is for, and where its Witty listens.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use serde_json::Value;
use witty_agents::{CONTROL_SOCKET, Caller, control_socket_beside};
use witty_core::CallerId;
use witty_platform::{APP_ID, own_euid};

/// The agent that this server is for, as its environment describes it.
pub(super) struct Agent {
    adapter: String,
    caller: CallerId,
    /// The terminal the environment names; `None` for an agent that is told apart by its calls.
    terminal: Option<u64>,
    /// Where the running server listens; `None` when that is not known.
    pub(super) socket: Option<PathBuf>,
}

impl Agent {
    /// The agent of kind `adapter`, told apart as `caller` says, in an environment read through `var`.
    pub(super) fn new(
        adapter: &str,
        caller: CallerId,
        var: impl Fn(&str) -> Option<OsString>,
    ) -> Self {
        let set = |name| var(name).filter(|v| !v.is_empty());
        let beside_hooks = set("WITTY_HOOK_SOCKET").map(|p| control_socket_beside(Path::new(&p)));
        let (terminal, socket) = match caller {
            // Only the server that numbered the terminal knows it by that number.
            CallerId::Terminal => {
                let terminal = set("WITTY_TERMINAL_ID").and_then(|t| t.to_str()?.parse().ok());
                (terminal, beside_hooks)
            }
            // Codex starts its MCP servers with neither variable.
            CallerId::Session => {
                let base = set("XDG_RUNTIME_DIR")
                    .map(PathBuf::from)
                    .filter(|base| base.is_absolute())
                    .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", own_euid())));
                let usual = base.join(APP_ID).join(CONTROL_SOCKET);
                (None, Some(beside_hooks.unwrap_or(usual)))
            }
        };
        Self {
            adapter: adapter.to_owned(),
            caller,
            terminal,
            socket,
        }
    }

    /// Whether it is known to run outside Witty.
    pub(super) fn is_outside(&self) -> bool {
        self.caller == CallerId::Terminal && self.terminal.is_none()
    }

    /// Who makes the tool call with these `params`.
    pub(super) fn caller(&self, params: &Value) -> Caller {
        let thread = match self.caller {
            CallerId::Terminal => None,
            CallerId::Session => params["_meta"]["threadId"].as_str().map(str::to_owned),
        };
        Caller {
            adapter: self.adapter.clone(),
            terminal: self.terminal,
            thread,
        }
    }
}
