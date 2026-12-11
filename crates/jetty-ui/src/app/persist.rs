//! What the window keeps of the settings file's thread
//! ([`jetty_config::SettingsFile`]): how long a menu choice waits before it is
//! written, which settings a reload must not overwrite while a save of them
//! is queued, and how a reload is held back for them.

use jetty_config::Settings;

/// How long after the last menu choice the file is written.
pub(super) const SAVE_DELAY: std::time::Duration = std::time::Duration::from_millis(500);

/// The settings whose saves [`jetty_config::SettingsFile::is_pending`] is asked about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PendingSetting {
    FontSize,
    TabStyle,
    TabPosition,
    ActivityPanelWidth,
    ActivityPanelOpen,
}

impl PendingSetting {
    /// The setting's catalogue key, which the file's pending counts are by.
    pub(super) fn key(self) -> &'static str {
        match self {
            Self::FontSize => "font.size_px",
            Self::TabStyle => "tabs.style",
            Self::TabPosition => "tabs.position",
            Self::ActivityPanelWidth => "activity_panel.width_px",
            Self::ActivityPanelOpen => "activity_panel.open_for_agents",
        }
    }
}

/// Whether a reload must keep the UI's value of `s`: a write is `queued`, or
/// the panel edge is being dragged (`dragging`) and the width is not saved
/// until release.
pub(super) fn held_during_drag(s: PendingSetting, queued: bool, dragging: bool) -> bool {
    queued || (dragging && s == PendingSetting::ActivityPanelWidth)
}

/// The reloaded settings to apply: a value with a save still pending keeps
/// what the UI last saw, because the file holds an older choice than the one
/// on screen. Edits made by hand while nothing is pending pass through.
pub(super) fn hold_pending(
    mut new: Settings,
    old: &Settings,
    pending: impl Fn(PendingSetting) -> bool,
) -> Settings {
    if pending(PendingSetting::FontSize) {
        new.font.size_px = old.font.size_px;
    }
    if pending(PendingSetting::TabStyle) {
        new.tabs.style = old.tabs.style;
    }
    if pending(PendingSetting::TabPosition) {
        new.tabs.position = old.tabs.position;
    }
    if pending(PendingSetting::ActivityPanelWidth) {
        new.activity_panel.width_px = old.activity_panel.width_px;
    }
    if pending(PendingSetting::ActivityPanelOpen) {
        new.activity_panel.open_for_agents = old.activity_panel.open_for_agents;
    }
    new
}

#[cfg(test)]
mod tests;
