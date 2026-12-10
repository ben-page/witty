//! Split direction and the flattened layout tree.

use crate::TerminalId;
use serde::{Deserialize, Serialize};

/// Direction of a split.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum SplitDir {
    /// Side by side.
    #[default]
    Right,
    /// Stacked.
    Down,
}

impl From<jetty_core::SplitDir> for SplitDir {
    fn from(d: jetty_core::SplitDir) -> Self {
        match d {
            jetty_core::SplitDir::Right => Self::Right,
            jetty_core::SplitDir::Down => Self::Down,
        }
    }
}

impl From<SplitDir> for jetty_core::SplitDir {
    fn from(d: SplitDir) -> Self {
        match d {
            SplitDir::Right => Self::Right,
            SplitDir::Down => Self::Down,
        }
    }
}

/// Deepest layout tree [`LayoutView::to_layout`] accepts.
pub const MAX_LAYOUT_DEPTH: usize = 64;

/// One node of a flattened layout tree.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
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
#[non_exhaustive]
pub struct LayoutView {
    /// Nodes in preorder.
    pub nodes: Vec<LayoutNode>,
}

/// A [`LayoutView`] could not be converted to a layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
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

impl LayoutView {
    /// Converts to a core layout, clamping ratios to 0.05..=0.95.
    ///
    /// # Errors
    /// See [`LayoutError`].
    pub fn to_layout(&self) -> Result<jetty_core::Layout, LayoutError> {
        fn build(
            nodes: &[LayoutNode],
            at: &mut usize,
            depth: usize,
        ) -> Result<jetty_core::Layout, LayoutError> {
            if depth > MAX_LAYOUT_DEPTH {
                return Err(LayoutError::TooDeep);
            }
            let node = *nodes.get(*at).ok_or(LayoutError::Truncated)?;
            *at += 1;
            match node {
                LayoutNode::Leaf(t) => Ok(jetty_core::Layout::Leaf(t.into())),
                LayoutNode::Split { dir, ratio } => {
                    if !ratio.is_finite() {
                        return Err(LayoutError::BadRatio);
                    }
                    let a = build(nodes, at, depth + 1)?;
                    let b = build(nodes, at, depth + 1)?;
                    Ok(jetty_core::Layout::Split {
                        dir: dir.into(),
                        ratio: ratio.clamp(0.05, 0.95),
                        a: Box::new(a),
                        b: Box::new(b),
                    })
                }
            }
        }
        if self.nodes.is_empty() {
            return Err(LayoutError::Empty);
        }
        let mut at = 0;
        let layout = build(&self.nodes, &mut at, 0)?;
        if at != self.nodes.len() {
            return Err(LayoutError::Trailing);
        }
        Ok(layout)
    }
}

impl From<&jetty_core::Layout> for LayoutView {
    fn from(layout: &jetty_core::Layout) -> Self {
        fn push(layout: &jetty_core::Layout, nodes: &mut Vec<LayoutNode>) {
            match layout {
                jetty_core::Layout::Leaf(t) => nodes.push(LayoutNode::Leaf((*t).into())),
                jetty_core::Layout::Split { dir, ratio, a, b } => {
                    nodes.push(LayoutNode::Split {
                        dir: (*dir).into(),
                        ratio: *ratio,
                    });
                    push(a, nodes);
                    push(b, nodes);
                }
            }
        }
        let mut nodes = Vec::new();
        push(layout, &mut nodes);
        Self { nodes }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(n: u64) -> TerminalId {
        TerminalId(n)
    }

    fn sample_core() -> jetty_core::Layout {
        use jetty_core::{Layout, SplitDir as CoreDir, TerminalId as CoreT};
        Layout::Split {
            dir: CoreDir::Down,
            ratio: 0.4,
            a: Box::new(Layout::Leaf(CoreT::from(1))),
            b: Box::new(Layout::Split {
                dir: CoreDir::Right,
                ratio: 0.5,
                a: Box::new(Layout::Leaf(CoreT::from(2))),
                b: Box::new(Layout::Leaf(CoreT::from(3))),
            }),
        }
    }

    #[test]
    fn layout_view_roundtrips_through_core_layout() {
        let core = sample_core();
        let view = LayoutView::from(&core);
        assert_eq!(view.nodes.len(), 5);
        assert_eq!(view.nodes[1], LayoutNode::Leaf(t(1)));
        assert_eq!(view.to_layout().unwrap(), core);
    }

    #[test]
    fn layout_view_clamps_and_rejects_bad_ratio() {
        let mut v = LayoutView {
            nodes: vec![
                LayoutNode::Split {
                    dir: SplitDir::Right,
                    ratio: 7.0,
                },
                LayoutNode::Leaf(t(1)),
                LayoutNode::Leaf(t(2)),
            ],
        };
        match v.to_layout().unwrap() {
            jetty_core::Layout::Split { ratio, .. } => assert!((ratio - 0.95).abs() < 1e-6),
            jetty_core::Layout::Leaf(_) => panic!("expected a split"),
        }
        v.nodes[0] = LayoutNode::Split {
            dir: SplitDir::Right,
            ratio: f32::NAN,
        };
        assert_eq!(v.to_layout(), Err(LayoutError::BadRatio));
    }

    #[test]
    fn layout_view_rejects_too_deep() {
        let deep = |splits: usize| {
            let mut v = LayoutView::default();
            for _ in 0..splits {
                v.nodes.push(LayoutNode::Split {
                    dir: SplitDir::Right,
                    ratio: 0.5,
                });
            }
            v.nodes.push(LayoutNode::Leaf(t(1)));
            for _ in 0..splits {
                v.nodes.push(LayoutNode::Leaf(t(1)));
            }
            v
        };
        assert!(deep(MAX_LAYOUT_DEPTH).to_layout().is_ok());
        assert_eq!(
            deep(MAX_LAYOUT_DEPTH + 1).to_layout(),
            Err(LayoutError::TooDeep)
        );
        assert_eq!(deep(1_000_000).to_layout(), Err(LayoutError::TooDeep));
    }

    #[test]
    fn layout_view_rejects_truncated_and_trailing() {
        let mut v = LayoutView::from(&sample_core());
        v.nodes.push(LayoutNode::Leaf(t(9)));
        assert_eq!(v.to_layout(), Err(LayoutError::Trailing));
        v.nodes.truncate(3);
        assert_eq!(v.to_layout(), Err(LayoutError::Truncated));
        v.nodes.clear();
        assert_eq!(v.to_layout(), Err(LayoutError::Empty));
    }
}
