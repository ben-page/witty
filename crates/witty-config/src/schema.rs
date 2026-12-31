//! The schema half: the settings, their defaults and validation, key
//! bindings, profiles, color schemes, notifications, the settings dialog's
//! catalogue, the shortcut clash query ([`check_chord`]), the pure parse of a
//! file's text and the pure edit of it ([`edit_text`]). Shared by both sides.
//! It names no file system, thread, clock, environment or watcher item (the
//! crate's `layering` test checks it); the I/O half ([`crate::io`]) reads,
//! watches and writes the file.

mod catalogue;
mod clipboard;
mod command;
mod edit;
mod file_read;
mod keys;
mod links;
mod menu_chords;
mod notifications;
mod panes;
mod paste;
mod profiles;
mod schemes;
mod selection;
mod settings;
mod shortcuts;
mod toml_table;

pub use catalogue::{AGENT_PANELS, AgentPanel, Applies, Category, Entry, Kind, entries, entry};
pub use clipboard::{ClipboardSettings, ProgramWrites};
pub use command::{CommandSplitError, join_command, split_command};
#[cfg(test)]
pub(crate) use edit::COMMENTED;
pub(crate) use edit::edit_with_defaults;
#[cfg(test)]
pub(crate) use edit::test_support;
pub use edit::{SettingEdit, SettingValue, edit_text};
pub use file_read::{FileRead, SaveOutcome};
pub use keys::{
    Action, Chord, bindings, chord_spelling, default_bindings, key_edit, parse_chord,
    set_action_chord,
};
pub use links::LinksSettings;
pub use menu_chords::{REFUSED_TOP_LETTERS, TOP_MENU_LETTERS, TopMenuLetter, menu_chord_menu};
pub use notifications::{NotificationSettings, NotifyWhen, TraySettings};
pub use panes::{DEFAULT_UNFOCUSED_DIM, PaneSettings};
pub use paste::{MAX_CONFIRM_OVER_KIB, PasteSettings};
pub use profiles::{
    Installed, InstalledAgent, InstalledShell, KNOWN_AGENTS, MAX_PROFILE_AGENT, MAX_PROFILE_ARGS,
    MAX_PROFILE_ENV, MAX_PROFILE_TEXT, Profile, ProfileCwd, ProfileCwdError, ProfileSplit,
    ProfileWrite, builtin_profiles, default_profiles, parse_profile_cwd, profile_bindings,
};
pub use schemes::{SCHEME_NAMES, scheme};
pub use selection::{DEFAULT_WORD_CHARS, MAX_WORD_CHARS_BYTES, SelectionSettings};
pub use settings::{
    ACTIVITY_PANEL_WIDTH_MAX, ACTIVITY_PANEL_WIDTH_MIN, ActivityPanelSettings,
    AgentMessagesSettings, ChordModifier, ColorScheme, CursorSettings, CursorStyle,
    DEFAULT_UI_FONT_SIZE, FontFeature, FontSettings, GpuSettings, KeyOverrides, KeyboardSettings,
    Loaded, MAX_FONT_FALLBACK_BYTES, MAX_FONT_FALLBACKS, MAX_FONT_FEATURES, MenuHints,
    MenuPosition, MenuSettings, NewTerminal, OverviewSettings, PanelChoice, PanelSide,
    PowerPreference, ProfileProblem, RepoMarker, Rgb, RowLayout, Settings,
    ShellIntegrationSettings, StatusSettings, TAB_MAX_WIDTH_DEFAULT, TAB_MAX_WIDTH_MAX,
    TAB_MAX_WIDTH_MIN, TabPosition, TabSettings, TabStyle, WindowMode, WindowSettings,
    WorkspaceSettings, profile_problems,
};
pub(crate) use settings::{parse, parse_with_defaults};
pub use shortcuts::{ChordCheck, ShortcutOwner, check_chord, menu_chord_holders};
