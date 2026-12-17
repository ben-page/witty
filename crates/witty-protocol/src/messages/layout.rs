//! Split direction and the flattened layout tree.

use crate::{MAX_LAYOUT_NODES, TerminalId, WireVec};
use serde::{Deserialize, Serialize};

/// Direction of a split.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SplitDir {
    /// Side by side.
    #[default]
    Right,
    /// Stacked.
    Down,
}

/// Deepest layout tree [`witty_core::Layout::try_from`](crate::convert) accepts.
pub const MAX_LAYOUT_DEPTH: usize = 64;

/// One node of a flattened layout tree.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub enum LayoutNode {
    /// A single terminal.
    Leaf(TerminalId),
    /// Two subtrees divided along `dir`, followed by the `a` subtree then the `b` subtree.
    Split {
        /// Split direction.
        dir: SplitDir,
        /// Fraction given to `a`.
        ratio: f32,
    },
}

/// Layout of a tab as a flat preorder node list (flat so hostile input cannot force deep
/// recursion while deserializing or dropping).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct LayoutView {
    /// Nodes in preorder (at most [`MAX_LAYOUT_NODES`]).
    pub nodes: WireVec<LayoutNode, MAX_LAYOUT_NODES>,
}

/// A [`LayoutView`] could not be converted to a layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LayoutError {
    /// No nodes.
    #[error("layout is empty")]
    Empty,
    /// The node list ended inside a split.
    #[error("layout is truncated")]
    Truncated,
    /// Nodes remain after the root tree is complete.
    #[error("layout has trailing nodes")]
    Trailing,
    /// Nesting deeper than [`MAX_LAYOUT_DEPTH`].
    #[error("layout is deeper than {MAX_LAYOUT_DEPTH}")]
    TooDeep,
    /// A split ratio was NaN or infinite.
    #[error("layout has a non-finite ratio")]
    BadRatio,
}
