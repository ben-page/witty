//! Settings types, defaults, parsing and validation.
//!
//! The internal `Problem` a rule finds is in `problem`; [`Rgb`] and
//! [`ColorScheme`] in `color`; each table, its check, the root [`Settings`]
//! and the whole-file rules in `sections`; the dialog's view of the `profiles`
//! rules in `profile_check`; the pure `parse` of a file's text in `parse`. The
//! file's [`load`](crate::load) is the I/O half's.

mod color;
mod features;
mod parse;
mod problem;
mod profile_check;
mod sections;
#[cfg(test)]
mod tests;

pub use color::{ColorScheme, Rgb};
pub(crate) use color::{MAX_CONTRAST, MIN_CONTRAST};
pub use features::{FontFeature, MAX_FONT_FEATURES};
pub use parse::Loaded;
pub(crate) use parse::{line_col, parse, parse_with_defaults};
pub(crate) use problem::Problem;
pub use profile_check::{ProfileProblem, profile_problems};
pub use sections::DEFAULT_UI_FONT_SIZE;
pub use sections::{
    ACTIVITY_PANEL_WIDTH_MAX, ACTIVITY_PANEL_WIDTH_MIN, ActivityPanelSettings,
    AgentMessagesSettings, ChordModifier, CursorSettings, CursorStyle, FontSettings, GpuSettings,
    KeyOverrides, KeyboardSettings, MAX_FONT_FALLBACK_BYTES, MAX_FONT_FALLBACKS, MenuHints,
    MenuPosition, MenuSettings, NewTerminal, OverviewSettings, PanelChoice, PanelSide,
    PowerPreference, RepoMarker, RowLayout, Settings, ShellIntegrationSettings, StatusSettings,
    TAB_MAX_WIDTH_DEFAULT, TAB_MAX_WIDTH_MAX, TAB_MAX_WIDTH_MIN, TabPosition, TabSettings,
    TabStyle, WindowMode, WindowSettings, WorkspaceSettings,
};
pub(crate) use sections::{
    DEFAULT_EMOJI_FONT, DEFAULT_UI_FONT, MAX_UI_FONT_SIZE, MIN_UI_FONT_SIZE, ui_font_or_default,
};
pub(crate) use sections::{
    MAX_FONT_SIZE, MAX_OPACITY, MAX_PAUSE_AFTER, MAX_SCROLLBACK, MAX_STATUS_SECS, MIN_FONT_SIZE,
    MIN_OPACITY, emoji_font_or_default, family_or_default, spelling,
};
