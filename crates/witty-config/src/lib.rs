//! Witty settings: the TOML config file, validation, live reload and key bindings.
//!
//! This is a leaf crate shared by the server (`shell`, `scrollback_lines`) and
//! the client (fonts, colors, tab style, bindings). It depends on `witty-core`
//! and `witty-platform` only, and must not depend on the GUI, the protocol, the
//! server or the client: key names in a [`Chord`] are plain strings that the
//! client maps to its own key type.
//!
//! It has two halves. [`schema`] is pure: the settings, their validation, key
//! bindings, profiles, schemes, the settings dialog's catalogue and the pure
//! edit of the file's text. [`io`] is the only half that touches the disk: it
//! loads, watches and writes the file, the write through `witty-platform`'s
//! file writer and lock (the schema half names no `witty_platform` item).
//! [`ConfigError`] is shared by both. Every item is also at the crate root.

#[cfg(test)]
mod layering;

mod error;
pub mod io;
pub mod schema;

pub use error::{ConfigError, WatchError};
pub use io::{
    SAVE_DELAY, Saved, SettingsFile, Watcher, load, load_with_installed, watch, watch_changes,
    write_settings,
};
pub use schema::{
    ACTIVITY_PANEL_WIDTH_MAX, ACTIVITY_PANEL_WIDTH_MIN, AGENT_PANELS, Action,
    ActivityPanelSettings, AgentMessagesSettings, AgentPanel, Applies, Category, Chord, ChordCheck,
    ChordModifier, ClipboardSettings, ColorScheme, CommandSplitError, CursorSettings, CursorStyle,
    DEFAULT_UI_FONT_SIZE, DEFAULT_UNFOCUSED_DIM, DEFAULT_WORD_CHARS, Entry, FileRead, FontFeature,
    FontSettings, GpuSettings, Installed, InstalledAgent, InstalledShell, KNOWN_AGENTS,
    KeyOverrides, KeyboardSettings, Kind, LinksSettings, Loaded, MAX_CONFIRM_OVER_KIB,
    MAX_FONT_FALLBACK_BYTES, MAX_FONT_FALLBACKS, MAX_FONT_FEATURES, MAX_PROFILE_AGENT,
    MAX_PROFILE_ARGS, MAX_PROFILE_ENV, MAX_PROFILE_TEXT, MAX_WORD_CHARS_BYTES, MenuHints,
    MenuPosition, MenuSettings, NewTerminal, NotificationSettings, NotifyWhen, OverviewSettings,
    PaneSettings, PanelChoice, PanelSide, PasteSettings, PowerPreference, Profile, ProfileCwd,
    ProfileCwdError, ProfileProblem, ProfileSplit, ProfileWrite, ProgramWrites,
    REFUSED_TOP_LETTERS, RepoMarker, Rgb, RowLayout, SCHEME_NAMES, SaveOutcome, SelectionSettings,
    SettingEdit, SettingValue, Settings, ShellIntegrationSettings, ShortcutOwner, StatusSettings,
    TAB_MAX_WIDTH_DEFAULT, TAB_MAX_WIDTH_MAX, TAB_MAX_WIDTH_MIN, TOP_MENU_LETTERS, TabPosition,
    TabSettings, TabStyle, TopMenuLetter, TraySettings, WindowMode, WindowSettings,
    WorkspaceSettings, bindings, builtin_profiles, check_chord, chord_spelling, default_bindings,
    default_profiles, edit_text, entries, entry, join_command, key_edit, menu_chord_holders,
    menu_chord_menu, parse_chord, parse_profile_cwd, profile_bindings, profile_problems, scheme,
    set_action_chord, split_command,
};
