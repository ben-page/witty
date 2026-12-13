//! The split ratios dragged in this window that the server does not have yet.

use std::collections::HashMap;

use jetty_core::{MAX_SPLIT_RATIO, MIN_SPLIT_RATIO, Rect};
use jetty_protocol::{LayoutNode, LayoutView, TerminalId};

use super::{Separator, separators};

/// Split ratios dragged in this window that the server does not have yet.
///
/// The server owns ratios (`ClientMsg::SetRatio`, sent once when a drag
/// ends). While dragging, and until the server's view carries the new
/// ratio, the local value is applied to every layout the server sends, so a
/// workspace update mid-drag (a title change) does not snap the split back.
/// A split is keyed by the first terminal of each side, which stays stable
/// when other panes are split or closed.
#[derive(Debug, Default)]
pub struct RatioOverrides(HashMap<(TerminalId, TerminalId), f32>);

/// Ratios closer than this are the same (both sides clamp the same way, so
/// a ratio the server stored comes back exactly; this only absorbs noise).
const RATIO_EPS: f32 = 1e-4;

/// Any area will do when only the split structure matters.
const UNIT: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 1.0,
    h: 1.0,
};

impl RatioOverrides {
    /// Records `ratio` for `sep`.
    pub fn set(&mut self, sep: &Separator, ratio: f32) {
        self.0.insert(
            (sep.a, sep.b),
            ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO),
        );
    }

    /// Writes the remembered ratios into `layout`.
    pub fn apply(&self, layout: &mut LayoutView) {
        if self.0.is_empty() {
            return;
        }
        for sep in separators(layout, UNIT) {
            if let Some(&r) = self.0.get(&(sep.a, sep.b))
                && let Some(LayoutNode::Split { ratio, .. }) = layout.nodes.get_mut(sep.node)
            {
                *ratio = r;
            }
        }
    }

    /// Takes the layouts the server just sent: forgets each override the
    /// server has caught up with (its split carries the same ratio) or whose
    /// split is gone, and keeps the rest (a drag in progress, or a ratio
    /// sent but not yet reflected).
    pub fn reconcile<'a>(&mut self, layouts: impl IntoIterator<Item = &'a LayoutView>) {
        if self.0.is_empty() {
            return;
        }
        // (split key, the server's ratio for it)
        let server: Vec<((TerminalId, TerminalId), f32)> = layouts
            .into_iter()
            .flat_map(|l| {
                separators(l, UNIT)
                    .into_iter()
                    .filter_map(|s| match l.nodes.get(s.node) {
                        Some(LayoutNode::Split { ratio, .. }) => Some(((s.a, s.b), *ratio)),
                        Some(LayoutNode::Leaf(_)) | None => None,
                    })
            })
            .collect();
        self.0.retain(|key, ours| {
            server
                .iter()
                .find(|(k, _)| k == key)
                .is_some_and(|(_, theirs)| (theirs - *ours).abs() > RATIO_EPS)
        });
    }

    /// Forgets every override (after reconnecting).
    #[cfg(test)]
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// True when no override is held.
    #[cfg(test)]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
