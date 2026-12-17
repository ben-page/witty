//! A workspace's capacity: at most [`MAX_WORKSPACE_TERMINALS`] terminals (invariant 7). Every operation that adds a
//! terminal to a workspace asks [`Model::room`] first and, with too little, returns `[WorkspaceFull(ws)]` and changes
//! nothing.

use super::Model;
use crate::ids::WorkspaceId;
use crate::model::MAX_WORKSPACE_TERMINALS;

impl Model {
    /// How many more terminals `ws` may take before it holds [`MAX_WORKSPACE_TERMINALS`]; 0 for an unknown workspace.
    #[must_use]
    pub fn room(&self, ws: WorkspaceId) -> usize {
        self.workspaces.get(&ws).map_or(0, |wk| {
            MAX_WORKSPACE_TERMINALS.saturating_sub(wk.terminals().len())
        })
    }
}

#[cfg(test)]
mod tests;
