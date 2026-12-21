//! Client preferences remembered across launches.

/// The scratch terminal's default height, as a fraction of the pane area.
pub const DEFAULT_SCRATCH_HEIGHT: f32 = 0.40;
/// The smallest scratch terminal height, as a fraction of the pane area.
pub const MIN_SCRATCH_HEIGHT: f32 = 0.15;
/// The largest scratch terminal height, as a fraction of the pane area.
pub const MAX_SCRATCH_HEIGHT: f32 = 0.90;

/// How the Overview groups its list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverviewGrouping {
    /// Under a heading per status (the default).
    #[default]
    Status,
    /// Under a section per workspace.
    Workspace,
}

/// The Overview's layout every window opens with: its grouping and the
/// Quiet and Recently closed folds. Never its Show filter or search: kept,
/// either would hide a Needs-you row on the next opening without saying so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverviewLayout {
    /// How the list is grouped.
    pub group: OverviewGrouping,
    /// The status view's Quiet heading is folded (the default).
    pub quiet_folded: bool,
    /// The status view's Recently Closed heading is folded (the default).
    pub closed_folded: bool,
}

impl Default for OverviewLayout {
    fn default() -> Self {
        Self {
            group: OverviewGrouping::Status,
            quiet_folded: true,
            closed_folded: true,
        }
    }
}

/// Per-workspace choices shared by all of its Git tabs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkspacePreferences {
    /// The user's last sidebar width in logical points. Window size limits apply only when drawing.
    pub git_sidebar_width: Option<u16>,
}

/// Client preferences remembered across launches (not settings: the user never edits them).
#[derive(Clone, Debug, PartialEq)]
pub struct ClientState {
    /// The scratch terminal's height as a fraction of the pane area.
    scratch_height: f32,
    /// Shared by File Browser and the File Tree in History.
    pub tree_sort: crate::git::explore::TreeSort,
    /// The Overview's layout.
    pub overview: OverviewLayout,
    /// Witty mode (the menu chords) is on: the value this window last knew, so it starts with it before the
    /// server answers.
    pub witty_mode: bool,
    /// Remembered by the stable workspace id, independent of renames and repository trust.
    pub workspaces: std::collections::BTreeMap<crate::WorkspaceId, WorkspacePreferences>,
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            scratch_height: DEFAULT_SCRATCH_HEIGHT,
            overview: OverviewLayout::default(),
            tree_sort: crate::git::explore::TreeSort::default(),
            witty_mode: true,
            workspaces: std::collections::BTreeMap::new(),
        }
    }
}

impl ClientState {
    /// The scratch terminal's height as a fraction of the pane area, always within the allowed range.
    #[must_use]
    pub fn scratch_height(&self) -> f32 {
        self.scratch_height
    }

    /// Sets the scratch height, clamped to the allowed range; NaN or infinite becomes the default.
    #[must_use]
    pub fn with_scratch_height(mut self, fraction: f32) -> Self {
        self.set_scratch_height(fraction);
        self
    }

    /// Update the height in place without copying workspace preferences during a drag.
    pub fn set_scratch_height(&mut self, fraction: f32) {
        self.scratch_height = if fraction.is_finite() {
            fraction.clamp(MIN_SCRATCH_HEIGHT, MAX_SCRATCH_HEIGHT)
        } else {
            DEFAULT_SCRATCH_HEIGHT
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_height_is_clamped_and_sanitized() {
        assert!(
            (ClientState::default()
                .with_scratch_height(0.0)
                .scratch_height()
                - 0.15)
                .abs()
                < f32::EPSILON
        );
        assert!(
            (ClientState::default()
                .with_scratch_height(2.0)
                .scratch_height()
                - 0.90)
                .abs()
                < f32::EPSILON
        );
        assert!(
            (ClientState::default()
                .with_scratch_height(f32::NAN)
                .scratch_height()
                - 0.40)
                .abs()
                < f32::EPSILON
        );
        assert!(
            (ClientState::default()
                .with_scratch_height(f32::INFINITY)
                .scratch_height()
                - 0.40)
                .abs()
                < f32::EPSILON
        );
        assert!(
            (ClientState::default()
                .with_scratch_height(0.5)
                .scratch_height()
                - 0.5)
                .abs()
                < f32::EPSILON
        );
    }
}
