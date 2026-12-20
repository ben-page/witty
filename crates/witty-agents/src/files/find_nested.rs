//! Finding a session file under dated folders on the agent host thread.

use std::path::Path;

use witty_core::AgentInput;
use witty_platform::nested_files;

use super::find::{MAX_FIND_ENTRIES, MAX_FOUND};

/// Answers [`AgentOutput::FindNested`](witty_core::AgentOutput::FindNested) on
/// `open_root`, the normalised root inside the adapter's file roots. Paths keep
/// their discovery order. The answer echoes the original request even on refusal.
pub(crate) fn find_nested_at(open_root: &Path, root: &str, depth: u8, suffix: &str) -> AgentInput {
    let paths = if Path::new(root).is_absolute() {
        nested_files(open_root, depth, suffix, MAX_FIND_ENTRIES, MAX_FOUND).unwrap_or_else(|e| {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::debug!(
                    root = %root.escape_debug(),
                    depth,
                    suffix = %suffix.escape_debug(),
                    error = %e,
                    "agent nested find failed"
                );
            }
            Vec::new()
        })
    } else {
        Vec::new()
    };
    AgentInput::FoundNested {
        root: root.to_owned(),
        depth,
        suffix: suffix.to_owned(),
        paths,
    }
}

#[cfg(test)]
mod tests;
