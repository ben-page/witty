//! How Claude Code takes part in messages between agents.

use witty_core::{AgentMessaging, AgentSessionId, CallerId, ForegroundProcess};

use super::ClaudeCodeAdapter;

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
}
