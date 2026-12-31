//! The settings catalogue: one [`Entry`] per single-value setting, in the
//! order the settings dialog shows them.
//!
//! Each entry knows its key, where and how the dialog shows it, when a change
//! applies, and how to read and write it on a [`Settings`]. Single values and
//! string lists (`font.fallbacks`, `shell`) have entries. Tables (`[keys]`,
//! `[[profiles]]`) have none: the dialog draws their pages by hand
//! ([`Category::Shortcuts`] edits `[keys]`; the Profiles page lists the
//! profiles).
//! Adding a setting is one entry; the tests check every entry against the
//! loader and `docs/user/settings.md`.

use serde::Serialize;
use serde::de::DeserializeOwned;

use std::path::Path;

use crate::schema::edit::{SettingEdit, SettingValue, edit_text};
use crate::schema::panes::{MAX_UNFOCUSED_DIM, MIN_UNFOCUSED_DIM};
use crate::schema::paste::MAX_CONFIRM_OVER_KIB;
use crate::schema::profiles::{MAX_PROFILE_ARGS, MAX_PROFILE_TEXT};
use crate::schema::schemes;
use crate::schema::selection::MAX_WORD_CHARS_BYTES;
use crate::schema::settings::{
    ACTIVITY_PANEL_WIDTH_MAX, ACTIVITY_PANEL_WIDTH_MIN, ActivityPanelSettings, ColorScheme,
    DEFAULT_EMOJI_FONT, DEFAULT_UI_FONT, FontSettings, MAX_CONTRAST, MAX_FONT_FALLBACKS,
    MAX_FONT_FEATURES, MAX_FONT_SIZE, MAX_OPACITY, MAX_PAUSE_AFTER, MAX_SCROLLBACK,
    MAX_STATUS_SECS, MAX_UI_FONT_SIZE, MIN_CONTRAST, MIN_FONT_SIZE, MIN_OPACITY, MIN_UI_FONT_SIZE,
    PanelChoice, Settings, TAB_MAX_WIDTH_MAX, TAB_MAX_WIDTH_MIN, emoji_font_or_default,
    family_or_default, spelling, ui_font_or_default,
};

/// A page of the settings dialog.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    /// Colours, fonts, cursor and opacity.
    Appearance,
    /// What a terminal starts with and keeps.
    Terminal,
    /// The tab bar, where new terminals open, the Overview, and the GPU a
    /// window asks for.
    TabsAndWindows,
    /// How windows show workspaces.
    Workspaces,
    /// Menu keys, input methods and the keyboard protocol.
    Keyboard,
    /// Every action's shortcut, `[keys]` (no entries: the dialog draws the
    /// list).
    Shortcuts,
    /// The profile list (no entries: the dialog draws the list).
    Profiles,
    /// The activity panel, the status thresholds and messages between agents.
    Agents,
    /// Notifications and the tray icon.
    Notifications,
}

impl Category {
    /// Every category, in the dialog's order.
    pub const ALL: &[Self] = &[
        Self::Appearance,
        Self::Terminal,
        Self::TabsAndWindows,
        Self::Workspaces,
        Self::Keyboard,
        Self::Shortcuts,
        Self::Profiles,
        Self::Agents,
        Self::Notifications,
    ];

    /// The name the dialog shows.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::Terminal => "Terminal",
            Self::TabsAndWindows => "Tabs & Windows",
            Self::Workspaces => "Workspaces",
            Self::Keyboard => "Keyboard",
            Self::Shortcuts => "Shortcuts",
            Self::Profiles => "Profiles",
            Self::Agents => "Agents",
            Self::Notifications => "Notifications",
        }
    }

    /// Words the dialog's search finds the page by, besides its entries:
    /// a page drawn by hand has rows the catalogue does not list.
    #[must_use]
    pub fn search_terms(self) -> &'static [&'static str] {
        match self {
            Self::Shortcuts => &["shortcut", "key", "binding"],
            Self::Profiles => &["profile", "launch"],
            Self::Workspaces => &["login", "autostart", "startup"],
            _ => &[],
        }
    }
}

/// When a change to a setting takes effect.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Applies {
    /// At once, everywhere.
    Now,
    /// In terminals started after the change.
    NewTerminals,
    /// In windows opened after the change.
    NewWindows,
    /// After Witty restarts.
    Restart,
}

/// The kind of value a setting holds, and so the control that edits it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// On or off: [`SettingValue::Bool`].
    Switch,
    /// One of a fixed set, each `(file value, display name)`:
    /// [`SettingValue::Str`].
    Choice(&'static [(&'static str, &'static str)]),
    /// A whole number in `min..=max`: [`SettingValue::Int`].
    Int {
        /// Smallest value the loader accepts.
        min: i64,
        /// Largest value the loader accepts.
        max: i64,
        /// One step of the control.
        step: i64,
        /// The unit shown after the number.
        unit: &'static str,
    },
    /// A number in `min..=max`: [`SettingValue::Float`].
    Float {
        /// Smallest value the loader accepts.
        min: f64,
        /// Largest value the loader accepts.
        max: f64,
        /// One step of the control.
        step: f64,
        /// Shown as a percentage (1.0 is 100%).
        percent: bool,
        /// Drawn as a slider over `min..=max` with its value box, not as a
        /// number field alone.
        slider: bool,
    },
    /// A font family name: [`SettingValue::Str`]; empty means the default.
    Font {
        /// Offer monospace families only.
        monospace: bool,
        /// The font an empty value stands for, when it is one font: the
        /// empty choice is named after it, and it is not offered again.
        empty: Option<&'static str>,
    },
    /// The name of a profile: [`SettingValue::Str`]; empty means the first
    /// profile.
    Profile,
    /// Free text: [`SettingValue::Str`], at most `max_bytes` bytes.
    Text {
        /// Longest value the loader accepts, in bytes.
        max_bytes: usize,
    },
    /// Regular expressions entered as quoted words, one per pattern.
    Patterns,
    /// OpenType font features entered as words: [`SettingValue::List`], each
    /// as [`FontFeature::parse`](crate::FontFeature::parse) reads it.
    Features {
        /// Most features the loader accepts.
        max: usize,
    },
    /// A list of font family names: [`SettingValue::List`], at most `max`.
    FontList {
        /// Most names the loader accepts.
        max: usize,
    },
    /// A command: [`SettingValue::List`], the program then its arguments.
    Command {
        /// Most words (program and arguments) the loader accepts.
        max_args: usize,
        /// Longest word the loader accepts, in bytes.
        max_bytes: usize,
    },
    /// A command template for opening files: [`SettingValue::Str`], where
    /// `"auto"` means automatic.
    EditorTemplate,
    /// Any of a fixed set, each `(file value, display name)`:
    /// [`SettingValue::List`] of the file values picked, in the set's order;
    /// empty for none, which is written as `[]`, not as the default.
    Flags(&'static [(&'static str, &'static str)]),
}

/// One single-value setting.
#[non_exhaustive]
#[derive(Debug)]
pub struct Entry {
    /// The dotted TOML path: `"scrollback_lines"` or `"font.size_px"`.
    pub key: &'static str,
    /// The dialog page it is on.
    pub category: Category,
    /// Its name in the dialog.
    pub label: &'static str,
    /// One short line under the label.
    pub hint: Option<&'static str>,
    /// Its value's kind.
    pub kind: Kind,
    /// When a change takes effect.
    pub applies: Applies,
    /// Whether the dialog shows a draft value in its window before Save.
    pub previews: bool,
    read: fn(&Settings) -> SettingValue,
    write: fn(&mut Settings, &SettingValue),
}

impl Entry {
    /// The setting's value in `s`.
    #[must_use]
    pub fn read(&self, s: &Settings) -> SettingValue {
        (self.read)(s)
    }

    /// Sets the setting in `s` to `v`. A value of the wrong variant, or one
    /// the field cannot hold (an unknown choice, a negative count), changes
    /// nothing. Ranges are not checked here: the loader checks them on Save.
    pub fn write(&self, s: &mut Settings, v: &SettingValue) {
        (self.write)(s, v);
    }

    /// The file edit that saves `v`. The key is removed, so the default
    /// applies, for an empty string of [`Kind::Font`] and [`Kind::Profile`],
    /// an empty list of [`Kind::FontList`] and [`Kind::Command`], and `""` or
    /// `"auto"` of [`Kind::EditorTemplate`]. An empty [`Kind::Flags`] is
    /// written as `[]`: none picked is not the default.
    #[must_use]
    pub fn edit(&self, v: &SettingValue) -> SettingEdit {
        let is_default = match (self.kind, v) {
            (Kind::Font { .. } | Kind::Profile, SettingValue::Str(s)) => s.is_empty(),
            (
                Kind::Patterns
                | Kind::Features { .. }
                | Kind::FontList { .. }
                | Kind::Command { .. },
                SettingValue::List(l),
            ) => l.is_empty(),
            (Kind::EditorTemplate, SettingValue::Str(s)) => s.is_empty() || s == "auto",
            _ => false,
        };
        SettingEdit {
            key: self.key,
            value: (!is_default).then(|| v.clone()),
        }
    }

    /// Whether the loader accepts `v` for this setting. Pure: it edits an
    /// empty text and loads the result.
    ///
    /// # Errors
    /// The loader's own message for `v` (the error's message, else its
    /// `Display`), without the file's path.
    pub fn check(&self, v: &SettingValue) -> Result<(), String> {
        edit_text(Path::new("config.toml"), "", &[self.edit(v)])
            .map(|_| ())
            .map_err(|e| e.message().map_or_else(|| e.to_string(), str::to_owned))
    }
}

/// Every entry, in the dialog's order: by category, then within a page.
#[must_use]
pub fn entries() -> &'static [Entry] {
    ENTRIES
}

/// The entry for a dotted key, if it has one.
#[must_use]
pub fn entry(key: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.key == key)
}

/// Settings for one adapter, identified by the id the server reports.
/// Each choice has its own key so concurrent windows can edit different agents.
#[non_exhaustive]
pub struct AgentPanel {
    /// Adapter id, independent of a profile's name or launch command.
    pub adapter: &'static str,
    /// The catalogue entry for this adapter's choice.
    pub entry: Entry,
    /// Columns to keep for a program with its own side-by-side file preview.
    pub native_preview_columns: Option<u16>,
    choice: fn(&ActivityPanelSettings) -> PanelChoice,
    set: fn(&mut ActivityPanelSettings, PanelChoice),
}

impl AgentPanel {
    /// Set an explicit choice for this agent only.
    pub fn set_open(&self, settings: &mut ActivityPanelSettings, open: bool) {
        (self.set)(
            settings,
            if open {
                PanelChoice::Open
            } else {
                PanelChoice::Closed
            },
        );
    }

    /// Copy this agent's choice while a write is pending.
    pub fn copy_choice(&self, from: &ActivityPanelSettings, to: &mut ActivityPanelSettings) {
        (self.set)(to, (self.choice)(from));
    }

    /// Whether to show activity once a command is available.
    #[must_use]
    pub fn is_open(&self, settings: &ActivityPanelSettings) -> bool {
        match (self.choice)(settings) {
            PanelChoice::Inherit => settings.open_for_agents,
            PanelChoice::Open => true,
            PanelChoice::Closed => false,
        }
    }
}

// Keep the typed access used in layout and the file key used by the
// settings dialog tied to the same field.
macro_rules! agent_panel {
    ($field:ident, $id:literal, $label:literal, $columns:expr, $hint:expr) => {
        AgentPanel {
            adapter: $id,
            native_preview_columns: $columns,
            choice: |s| s.$field,
            set: |s, choice| s.$field = choice,
            entry: Entry {
                key: concat!("activity_panel.", stringify!($field)),
                category: Category::Agents,
                label: $label,
                hint: $hint,
                kind: Kind::Choice(&[
                    ("inherit", "Use default"),
                    ("open", "Open"),
                    ("closed", "Closed"),
                ]),
                applies: Applies::Now,
                previews: false,
                read: |s| choice(s.activity_panel.$field),
                write: |s, v| set_choice(&mut s.activity_panel.$field, v),
            },
        }
    };
}

const CLAUDE: AgentPanel = agent_panel!(
    claude_code,
    "claude-code",
    "Claude Code activity",
    None,
    None
);
// Codex CLI 0.180.0, tui/src/app/side_pane.rs, MIN_SPLIT_WIDTH.
const CODEX: AgentPanel = agent_panel!(
    codex,
    "codex",
    "Codex activity",
    Some(100),
    Some("Keeps 100 columns for Codex and its file preview")
);
const ANTIGRAVITY: AgentPanel = agent_panel!(
    antigravity,
    "antigravity",
    "Antigravity activity",
    None,
    None
);

/// Per-agent panel preferences. Agents without a dedicated setting share
/// `activity_panel.open_for_agents`.
pub const AGENT_PANELS: &[AgentPanel] = &[CLAUDE, CODEX, ANTIGRAVITY];

fn set_bool(field: &mut bool, v: &SettingValue) {
    if let SettingValue::Bool(b) = v {
        *field = *b;
    }
}

/// A choice field's file value: its [`spelling`].
fn choice<T: Serialize>(field: T) -> SettingValue {
    SettingValue::Str(spelling(field))
}

/// Sets a choice field from its file value, through the loader's own parsing.
fn set_choice<T: DeserializeOwned>(field: &mut T, v: &SettingValue) {
    if let SettingValue::Str(s) = v
        && let Ok(value) = toml::Value::String(s.clone()).try_into()
    {
        *field = value;
    }
}

/// A flags field's value: the file values of `set` it holds (`held`), in
/// `set`'s order whatever the file's, so an untick and re-tick is no edit.
fn flags(set: &[(&str, &str)], held: &[&str]) -> SettingValue {
    let picked = set
        .iter()
        .filter(|(v, _)| held.contains(v))
        .map(|(v, _)| (*v).to_owned());
    SettingValue::List(picked.collect())
}

/// Sets a flags field from its file values, each through the loader's own
/// parsing; a value it does not take changes nothing.
fn set_flags<T: DeserializeOwned>(field: &mut Vec<T>, v: &SettingValue) {
    if let SettingValue::List(words) = v
        && let Ok(flags) = words
            .iter()
            .map(|w| toml::Value::String(w.clone()).try_into())
            .collect()
    {
        *field = flags;
    }
}

fn int<T: TryInto<i64>>(field: T) -> SettingValue {
    SettingValue::Int(field.try_into().unwrap_or(i64::MAX))
}

fn set_int<T: TryFrom<i64>>(field: &mut T, v: &SettingValue) {
    if let SettingValue::Int(i) = v
        && let Ok(n) = T::try_from(*i)
    {
        *field = n;
    }
}

#[allow(clippy::cast_possible_truncation)] // the field is f32; the loader checks the range
fn set_f32(field: &mut f32, v: &SettingValue) {
    if let SettingValue::Float(f) = v {
        *field = *f as f32;
    }
}

/// An optional name; `None` reads as empty.
fn name_or_none(field: Option<&String>) -> SettingValue {
    SettingValue::Str(field.cloned().unwrap_or_default())
}

/// Sets an optional name; empty sets `None`.
fn set_name_or_none(field: &mut Option<String>, v: &SettingValue) {
    if let SettingValue::Str(s) = v {
        *field = (!s.is_empty()).then(|| s.clone());
    }
}

#[allow(clippy::cast_possible_wrap)] // 1,000,000 fits an i64
const SCROLLBACK_MAX: i64 = MAX_SCROLLBACK as i64;
const CONFIRM_OVER_KIB_MAX: i64 = MAX_CONFIRM_OVER_KIB as i64;

const STATUS_SECS: Kind = Kind::Int {
    min: 1,
    max: MAX_STATUS_SECS as i64,
    step: 1,
    unit: "s",
};

/// The menu chord modifiers, as `menus.chord_modifiers` offers them.
const CHORD_MODIFIERS: &[(&str, &str)] = &[("ctrl", "Ctrl"), ("alt", "Alt")];

static ENTRIES: &[Entry] = &[
    // Appearance
    Entry {
        key: "colors.scheme",
        category: Category::Appearance,
        label: "Colour scheme",
        hint: None,
        kind: Kind::Choice(schemes::SCHEME_CHOICES),
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::Str(s.colors.name().to_owned()),
        // The whole scheme, so preview and Save see its colours. The contrast is not the scheme's.
        write: |s, v| {
            if let SettingValue::Str(name) = v
                && let Some(scheme) = schemes::scheme(name)
            {
                s.colors = ColorScheme {
                    minimum_contrast: s.colors.minimum_contrast,
                    ..scheme
                };
            }
        },
    },
    Entry {
        key: "colors.minimum_contrast",
        category: Category::Appearance,
        label: "Minimum contrast",
        hint: Some("Lightens or darkens text that is hard to read; 1 is off, 4.5 suits most text"),
        kind: Kind::Float {
            min: MIN_CONTRAST,
            max: MAX_CONTRAST,
            step: 0.5,
            percent: false,
            slider: false,
        },
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::from_f32(s.colors.minimum_contrast),
        write: |s, v| set_f32(&mut s.colors.minimum_contrast, v),
    },
    Entry {
        key: "font.family",
        category: Category::Appearance,
        label: "Font",
        hint: Some("Empty uses bundled Monaspace Neon NF"),
        kind: Kind::Font {
            monospace: true,
            empty: Some(FontSettings::DEFAULT_FAMILY),
        },
        applies: Applies::Now,
        previews: true,
        read: |s| name_or_none(s.font.family.as_ref()),
        write: |s, v| {
            if let SettingValue::Str(name) = v {
                s.font.family = family_or_default(name);
            }
        },
    },
    Entry {
        key: "font.size_px",
        category: Category::Appearance,
        label: "Font size",
        hint: Some("In pixels"),
        kind: Kind::Float {
            min: MIN_FONT_SIZE,
            max: MAX_FONT_SIZE,
            step: 0.5,
            percent: false,
            slider: false,
        },
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::from_f32(s.font.size_px),
        write: |s, v| set_f32(&mut s.font.size_px, v),
    },
    Entry {
        key: "font.ligatures",
        category: Category::Appearance,
        label: "Ligatures",
        hint: Some("Joins punctuation such as -> and != when the font has a ligature"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::Bool(s.font.ligatures),
        write: |s, v| set_bool(&mut s.font.ligatures, v),
    },
    Entry {
        key: "font.features",
        category: Category::Appearance,
        label: "Font features",
        hint: Some("OpenType tags for the main font, such as cv01=2 or -ss03"),
        kind: Kind::Features {
            max: MAX_FONT_FEATURES,
        },
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::List(s.font.features.clone()),
        write: |s, v| {
            if let SettingValue::List(features) = v {
                s.font.features.clone_from(features);
            }
        },
    },
    Entry {
        key: "emoji_font",
        category: Category::Appearance,
        label: "Emoji font",
        hint: Some("Empty uses Noto Color Emoji"),
        kind: Kind::Font {
            monospace: false,
            empty: Some(DEFAULT_EMOJI_FONT),
        },
        applies: Applies::Now,
        previews: true,
        // The default font reads as empty: choosing it is no change.
        read: |s| {
            let name = if s.emoji_font == DEFAULT_EMOJI_FONT {
                ""
            } else {
                s.emoji_font.as_str()
            };
            SettingValue::Str(name.to_owned())
        },
        write: |s, v| {
            if let SettingValue::Str(name) = v {
                s.emoji_font = emoji_font_or_default(name.clone());
            }
        },
    },
    Entry {
        key: "font.fallbacks",
        category: Category::Appearance,
        label: "Fallback fonts",
        hint: Some("Tried in order for characters the font lacks"),
        kind: Kind::FontList {
            max: MAX_FONT_FALLBACKS,
        },
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::List(s.font.fallbacks.clone()),
        write: |s, v| {
            if let SettingValue::List(names) = v {
                s.font.fallbacks.clone_from(names);
            }
        },
    },
    Entry {
        key: "ui_font",
        category: Category::Appearance,
        label: "UI font",
        hint: Some("Menus, tabs and dialogs. Empty uses bundled Inter"),
        kind: Kind::Font {
            monospace: false,
            empty: Some(DEFAULT_UI_FONT),
        },
        applies: Applies::Now,
        previews: true,
        read: |s| name_or_none(s.ui_font.as_ref()),
        write: |s, v| {
            if let SettingValue::Str(name) = v {
                s.ui_font = ui_font_or_default(name);
            }
        },
    },
    Entry {
        key: "ui_font_size_px",
        category: Category::Appearance,
        label: "UI font size",
        hint: Some("In pixels. Menus, tabs and dialogs scale with it"),
        kind: Kind::Float {
            min: MIN_UI_FONT_SIZE,
            max: MAX_UI_FONT_SIZE,
            step: 0.5,
            percent: false,
            slider: false,
        },
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::from_f32(s.ui_font_size_px),
        write: |s, v| set_f32(&mut s.ui_font_size_px, v),
    },
    Entry {
        key: "cursor.style",
        category: Category::Appearance,
        label: "Cursor shape",
        hint: Some("Until the program in the terminal chooses its own"),
        kind: Kind::Choice(&[
            ("block", "Block"),
            ("beam", "Beam"),
            ("underline", "Underline"),
        ]),
        applies: Applies::Now,
        previews: true,
        read: |s| choice(s.cursor.style),
        write: |s, v| set_choice(&mut s.cursor.style, v),
    },
    Entry {
        key: "window.opacity",
        category: Category::Appearance,
        label: "Background opacity",
        hint: Some(
            "Needs a compositor with transparency; a window opened at 100% stays opaque until reopened",
        ),
        kind: Kind::Float {
            min: MIN_OPACITY,
            max: MAX_OPACITY,
            step: 0.05,
            percent: true,
            slider: false,
        },
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::from_f32(s.window.opacity),
        write: |s, v| set_f32(&mut s.window.opacity, v),
    },
    Entry {
        key: "panes.unfocused_dim",
        category: Category::Appearance,
        label: "Dim unfocused panes",
        hint: Some("With panes split, how far the ones without the keyboard fade; 0% turns it off"),
        kind: Kind::Float {
            min: MIN_UNFOCUSED_DIM,
            max: MAX_UNFOCUSED_DIM,
            step: 0.05,
            percent: true,
            slider: false,
        },
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::from_f32(s.panes.unfocused_dim),
        write: |s, v| set_f32(&mut s.panes.unfocused_dim, v),
    },
    // Terminal
    Entry {
        key: "default_profile",
        category: Category::Terminal,
        label: "Default profile",
        hint: Some("The profile New Tab starts"),
        kind: Kind::Profile,
        applies: Applies::Now,
        previews: false,
        read: |s| name_or_none(s.default_profile.as_ref()),
        write: |s, v| set_name_or_none(&mut s.default_profile, v),
    },
    Entry {
        key: "shell",
        category: Category::Terminal,
        label: "Shell",
        hint: Some("Program and arguments; blank uses your login shell"),
        kind: Kind::Command {
            max_args: MAX_PROFILE_ARGS,
            max_bytes: MAX_PROFILE_TEXT,
        },
        applies: Applies::NewTerminals,
        previews: false,
        read: |s| SettingValue::List(s.shell.clone().unwrap_or_default()),
        write: |s, v| {
            if let SettingValue::List(words) = v {
                s.shell = (!words.is_empty()).then(|| words.clone());
            }
        },
    },
    Entry {
        key: "scrollback_lines",
        category: Category::Terminal,
        label: "Scrollback",
        hint: Some("History kept per terminal"),
        kind: Kind::Int {
            min: 0,
            max: SCROLLBACK_MAX,
            step: 1000,
            unit: "lines",
        },
        applies: Applies::NewTerminals,
        previews: false,
        read: |s| int(s.scrollback_lines),
        write: |s, v| set_int(&mut s.scrollback_lines, v),
    },
    Entry {
        key: "grapheme_clustering",
        category: Category::Terminal,
        label: "Grapheme clustering",
        hint: Some("Join emoji sequences. Some apps may misplace the cursor."),
        kind: Kind::Switch,
        applies: Applies::NewTerminals,
        previews: false,
        read: |s| SettingValue::Bool(s.grapheme_clustering),
        write: |s, v| set_bool(&mut s.grapheme_clustering, v),
    },
    Entry {
        key: "selection.word_chars",
        category: Category::Terminal,
        label: "Word characters",
        hint: Some("Besides letters and digits, what a double-click word takes in"),
        kind: Kind::Text {
            max_bytes: MAX_WORD_CHARS_BYTES,
        },
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Str(s.selection.word_chars.clone()),
        write: |s, v| {
            if let SettingValue::Str(chars) = v {
                s.selection.word_chars.clone_from(chars);
            }
        },
    },
    Entry {
        key: "selection.quick_select_patterns",
        category: Category::Terminal,
        label: "Quick Select patterns",
        hint: Some("Copy-only regular expressions, each in single quotes and separated by spaces"),
        kind: Kind::Patterns,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::List(s.selection.quick_select_patterns.clone()),
        write: |s, v| {
            if let SettingValue::List(items) = v {
                s.selection.quick_select_patterns.clone_from(items);
            }
        },
    },
    Entry {
        key: "paste.confirm_line_breaks",
        category: Category::Terminal,
        label: "Ask before multi-line paste",
        hint: Some(
            "When the program hasn't turned on bracketed paste, lines could run as commands",
        ),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.paste.confirm_line_breaks),
        write: |s, v| set_bool(&mut s.paste.confirm_line_breaks, v),
    },
    Entry {
        key: "paste.confirm_over_kib",
        category: Category::Terminal,
        label: "Ask before large paste",
        hint: Some("Above this size; 0 turns it off"),
        kind: Kind::Int {
            min: 0,
            max: CONFIRM_OVER_KIB_MAX,
            step: 16,
            unit: "KiB",
        },
        applies: Applies::Now,
        previews: false,
        read: |s| int(s.paste.confirm_over_kib),
        write: |s, v| set_int(&mut s.paste.confirm_over_kib, v),
    },
    Entry {
        key: "paste.trim_final_line_break",
        category: Category::Terminal,
        label: "Trim final line break",
        hint: Some("A copied single line pastes without its line break"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.paste.trim_final_line_break),
        write: |s, v| set_bool(&mut s.paste.trim_final_line_break, v),
    },
    Entry {
        key: "clipboard.program_writes",
        category: Category::Terminal,
        label: "Programs can copy",
        hint: Some(
            "A program in the focused terminal can replace the clipboard. Programs can never read it",
        ),
        kind: Kind::Choice(&[
            ("allow", "Allow"),
            ("ask", "Ask each time"),
            ("deny", "Never"),
        ]),
        applies: Applies::Now,
        previews: false,
        read: |s| choice(s.clipboard.program_writes),
        write: |s, v| set_choice(&mut s.clipboard.program_writes, v),
    },
    Entry {
        key: "shell_integration.enabled",
        category: Category::Terminal,
        label: "Shell integration",
        hint: Some("Shells report prompts, commands and folders to Witty"),
        kind: Kind::Switch,
        applies: Applies::NewTerminals,
        previews: false,
        read: |s| SettingValue::Bool(s.shell_integration.enabled),
        write: |s, v| set_bool(&mut s.shell_integration.enabled, v),
    },
    Entry {
        key: "panes.mark_failed_commands",
        category: Category::Terminal,
        label: "Mark failed commands",
        hint: Some("A red bar beside each command that failed; needs shell integration"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.panes.mark_failed_commands),
        write: |s, v| set_bool(&mut s.panes.mark_failed_commands, v),
    },
    Entry {
        key: "links.open_text_file_previews",
        category: Category::Terminal,
        label: "Open text file previews",
        hint: Some("Ctrl+click to preview text and Markdown beside the terminal"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.links.open_text_file_previews),
        write: |s, v| set_bool(&mut s.links.open_text_file_previews, v),
    },
    Entry {
        key: "links.open_image_file_previews",
        category: Category::Terminal,
        label: "Open image file previews",
        hint: Some("Ctrl+click to preview PNG and JPEG images beside the terminal"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.links.open_image_file_previews),
        write: |s, v| set_bool(&mut s.links.open_image_file_previews, v),
    },
    Entry {
        key: "links.editor",
        category: Category::Terminal,
        label: "Open files in",
        hint: Some("External editor command with {file}, {line} and {col}"),
        kind: Kind::EditorTemplate,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Str(s.links.editor.clone()),
        write: |s, v| {
            if let SettingValue::Str(template) = v {
                s.links.editor = if template.is_empty() {
                    "auto".to_owned()
                } else {
                    template.clone()
                };
            }
        },
    },
    Entry {
        key: "links.editor_in_tab",
        category: Category::Terminal,
        label: "Editor runs in a tab",
        hint: Some(
            "For a template whose terminal editor Witty doesn't know; not used with Automatic",
        ),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.links.editor_in_tab),
        write: |s, v| set_bool(&mut s.links.editor_in_tab, v),
    },
    // Tabs & Windows
    Entry {
        key: "tabs.style",
        category: Category::TabsAndWindows,
        label: "Tab style",
        hint: Some("When tabs don't fit: wrap onto more rows, or scroll"),
        kind: Kind::Choice(&[("wrap", "Wrap"), ("scroll", "Scroll")]),
        applies: Applies::Now,
        previews: true,
        read: |s| choice(s.tabs.style),
        write: |s, v| set_choice(&mut s.tabs.style, v),
    },
    Entry {
        key: "tabs.position",
        category: Category::TabsAndWindows,
        label: "Tab position",
        hint: None,
        kind: Kind::Choice(&[("top", "Top"), ("bottom", "Bottom")]),
        applies: Applies::Now,
        previews: true,
        read: |s| choice(s.tabs.position),
        write: |s, v| set_choice(&mut s.tabs.position, v),
    },
    Entry {
        key: "tabs.max_width_px",
        category: Category::TabsAndWindows,
        label: "Longest tab",
        hint: Some("In points for the whole tab. Wrapped rows can grow to fill the bar."),
        kind: Kind::Float {
            min: TAB_MAX_WIDTH_MIN as f64,
            max: TAB_MAX_WIDTH_MAX as f64,
            step: 1.0,
            percent: false,
            slider: true,
        },
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::from_f32(s.tabs.max_width_px),
        write: |s, v| set_f32(&mut s.tabs.max_width_px, v),
    },
    Entry {
        key: "tabs.wheel_switches",
        category: Category::TabsAndWindows,
        label: "Mouse wheel switches tabs",
        hint: Some("Over the tab bar"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.tabs.wheel_switches),
        write: |s, v| set_bool(&mut s.tabs.wheel_switches, v),
    },
    Entry {
        key: "tabs.show_agent_icons",
        category: Category::TabsAndWindows,
        label: "Show agent icons",
        hint: Some("Before the tab title, for the focused pane"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::Bool(s.tabs.show_agent_icons),
        write: |s, v| set_bool(&mut s.tabs.show_agent_icons, v),
    },
    Entry {
        key: "tabs.show_agent_branches",
        category: Category::TabsAndWindows,
        label: "Show Git branches on agent tabs",
        hint: Some("Click a branch to open Git"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::Bool(s.tabs.show_agent_branches),
        write: |s, v| set_bool(&mut s.tabs.show_agent_branches, v),
    },
    Entry {
        key: "tabs.repo_marker",
        category: Category::TabsAndWindows,
        label: "Repo marker",
        hint: Some("How a tab shows its git repo"),
        kind: Kind::Choice(&[("dot", "Dot"), ("underline", "Underline")]),
        applies: Applies::Now,
        previews: true,
        read: |s| choice(s.tabs.repo_marker),
        write: |s, v| set_choice(&mut s.tabs.repo_marker, v),
    },
    Entry {
        key: "menus.position",
        category: Category::TabsAndWindows,
        label: "Menu bar position",
        hint: None,
        kind: Kind::Choice(&[("top", "Top"), ("bottom", "Bottom")]),
        applies: Applies::Now,
        previews: true,
        read: |s| choice(s.menus.position),
        write: |s, v| set_choice(&mut s.menus.position, v),
    },
    Entry {
        key: "new_terminal",
        category: Category::TabsAndWindows,
        label: "New Tab opens in",
        hint: Some("Where New Tab starts a terminal"),
        kind: Kind::Choice(&[("tab", "A tab"), ("window", "A new window")]),
        applies: Applies::Now,
        previews: false,
        read: |s| choice(s.new_terminal),
        write: |s, v| set_choice(&mut s.new_terminal, v),
    },
    Entry {
        key: "overview.rows",
        category: Category::TabsAndWindows,
        label: "Overview rows",
        hint: Some("Auto uses one line when the list is wide enough"),
        kind: Kind::Choice(&[
            ("auto", "Auto"),
            ("one-line", "One line"),
            ("two-line", "Two lines"),
        ]),
        applies: Applies::Now,
        previews: true,
        read: |s| choice(s.overview.rows),
        write: |s, v| set_choice(&mut s.overview.rows, v),
    },
    Entry {
        key: "gpu.power_preference",
        category: Category::TabsAndWindows,
        label: "GPU",
        hint: Some(
            "Which GPU a window asks for; WGPU_POWER_PREF in a window's environment overrides it",
        ),
        kind: Kind::Choice(&[
            ("low", "Low power"),
            ("high", "High performance"),
            ("none", "No preference"),
        ]),
        applies: Applies::NewWindows,
        previews: false,
        read: |s| choice(s.gpu.power_preference),
        write: |s, v| set_choice(&mut s.gpu.power_preference, v),
    },
    // Workspaces
    Entry {
        key: "workspaces.window_mode",
        category: Category::Workspaces,
        label: "Window mode",
        hint: Some(
            "Freeform lets you group workspaces across any number of windows. Single window keeps all workspaces together. Window per workspace opens each workspace in its own window.",
        ),
        kind: Kind::Choice(&[
            ("switcher", "Freeform"),
            ("single", "Single window"),
            ("window", "Window per workspace"),
        ]),
        applies: Applies::Now,
        previews: false,
        read: |s| choice(s.workspaces.window_mode),
        write: |s, v| set_choice(&mut s.workspaces.window_mode, v),
    },
    Entry {
        key: "workspaces.hide_single_switcher",
        category: Category::Workspaces,
        label: "Hide the switcher when this window has one workspace",
        hint: Some("You can still switch from the Workspace menu."),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.workspaces.hide_single_switcher),
        write: |s, v| set_bool(&mut s.workspaces.hide_single_switcher, v),
    },
    Entry {
        key: "workspaces.auto_per_repo",
        category: Category::Workspaces,
        label: "A workspace per repository",
        hint: Some("New tabs go to their repository's workspace"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.workspaces.auto_per_repo),
        write: |s, v| set_bool(&mut s.workspaces.auto_per_repo, v),
    },
    // Keyboard
    Entry {
        key: "menus.alt_tap",
        category: Category::Keyboard,
        label: "Tap Alt for menu mode",
        hint: Some("A lone Alt tap enters menu mode"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.menus.alt_tap),
        write: |s, v| set_bool(&mut s.menus.alt_tap, v),
    },
    Entry {
        key: "menus.hints",
        category: Category::Keyboard,
        label: "Menu letter hints",
        hint: Some("Never: letters show only in menus opened from the keyboard"),
        kind: Kind::Choice(&[("always", "Always"), ("never", "Never")]),
        applies: Applies::Now,
        previews: false,
        read: |s| choice(s.menus.hints),
        write: |s, v| set_choice(&mut s.menus.hints, v),
    },
    Entry {
        key: "menus.chord_modifiers",
        category: Category::Keyboard,
        label: "Menu shortcut keys",
        hint: Some("Ctrl or Alt with a menu's letter opens it; neither turns them off"),
        kind: Kind::Flags(CHORD_MODIFIERS),
        applies: Applies::Now,
        previews: false,
        read: |s| {
            let held: Vec<&str> = s.menus.chord_modifiers.iter().map(|m| m.name()).collect();
            flags(CHORD_MODIFIERS, &held)
        },
        write: |s, v| set_flags(&mut s.menus.chord_modifiers, v),
    },
    Entry {
        key: "keyboard.ime",
        category: Category::Keyboard,
        label: "Input methods",
        hint: Some("Off: no input method composes in terminals"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.keyboard.ime),
        write: |s, v| set_bool(&mut s.keyboard.ime, v),
    },
    Entry {
        key: "keyboard.kitty_protocol",
        category: Category::Keyboard,
        label: "Kitty keyboard protocol",
        hint: Some("Off: programs get the old key encoding"),
        kind: Kind::Switch,
        applies: Applies::NewTerminals,
        previews: false,
        read: |s| SettingValue::Bool(s.keyboard.kitty_protocol),
        write: |s, v| set_bool(&mut s.keyboard.kitty_protocol, v),
    },
    // Agents
    Entry {
        key: "activity_panel.side",
        category: Category::Agents,
        label: "Activity panel side",
        hint: None,
        kind: Kind::Choice(&[("left", "Left"), ("right", "Right")]),
        applies: Applies::Now,
        previews: true,
        read: |s| choice(s.activity_panel.side),
        write: |s, v| set_choice(&mut s.activity_panel.side, v),
    },
    Entry {
        key: "activity_panel.width_px",
        category: Category::Agents,
        label: "Activity panel width",
        hint: Some("In points; dragging the panel's edge also sets it"),
        kind: Kind::Float {
            min: ACTIVITY_PANEL_WIDTH_MIN as f64,
            max: ACTIVITY_PANEL_WIDTH_MAX as f64,
            step: 10.0,
            percent: false,
            slider: false,
        },
        applies: Applies::Now,
        previews: true,
        read: |s| SettingValue::from_f32(s.activity_panel.width_px),
        write: |s, v| set_f32(&mut s.activity_panel.width_px, v),
    },
    Entry {
        key: "activity_panel.open_for_agents",
        category: Category::Agents,
        label: "Open activity by default",
        hint: Some("Applies to agents that use the default"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.activity_panel.open_for_agents),
        write: |s, v| set_bool(&mut s.activity_panel.open_for_agents, v),
    },
    CLAUDE.entry,
    CODEX.entry,
    ANTIGRAVITY.entry,
    Entry {
        key: "status.long_running_secs",
        category: Category::Agents,
        label: "Working after",
        hint: Some("A foreground command running this long counts as Working"),
        kind: STATUS_SECS,
        applies: Applies::Now,
        previews: false,
        read: |s| int(s.status.long_running_secs),
        write: |s, v| set_int(&mut s.status.long_running_secs, v),
    },
    Entry {
        key: "status.quiet_after_secs",
        category: Category::Agents,
        label: "Gone quiet after",
        hint: Some("Silence this long after busy output counts as Gone quiet"),
        kind: STATUS_SECS,
        applies: Applies::Now,
        previews: false,
        read: |s| int(s.status.quiet_after_secs),
        write: |s, v| set_int(&mut s.status.quiet_after_secs, v),
    },
    Entry {
        key: "status.busy_min_secs",
        category: Category::Agents,
        label: "Busy for at least",
        hint: Some("Output must flow this long before silence counts"),
        kind: STATUS_SECS,
        applies: Applies::Now,
        previews: false,
        read: |s| int(s.status.busy_min_secs),
        write: |s, v| set_int(&mut s.status.busy_min_secs, v),
    },
    Entry {
        key: "agent_messages.pause_after",
        category: Category::Agents,
        label: "Ask after this many messages",
        hint: Some("Between two agents, without you"),
        kind: Kind::Int {
            min: 1,
            max: MAX_PAUSE_AFTER as i64,
            step: 1,
            unit: "",
        },
        applies: Applies::Now,
        previews: false,
        read: |s| int(s.agent_messages.pause_after),
        write: |s, v| set_int(&mut s.agent_messages.pause_after, v),
    },
    // Notifications
    Entry {
        key: "notifications.enabled",
        category: Category::Notifications,
        label: "Notifications",
        hint: Some("Off: no notifications at all"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.notifications.enabled),
        write: |s, v| set_bool(&mut s.notifications.enabled, v),
    },
    Entry {
        key: "notifications.when",
        category: Category::Notifications,
        label: "When to notify",
        hint: Some("Unfocused: only while no Witty window has focus"),
        kind: Kind::Choice(&[("unfocused", "Unfocused"), ("always", "Always")]),
        applies: Applies::Now,
        previews: false,
        read: |s| choice(s.notifications.when),
        write: |s, v| set_choice(&mut s.notifications.when, v),
    },
    Entry {
        key: "notifications.needs_you",
        category: Category::Notifications,
        label: "Needs you",
        hint: Some("A terminal needs you"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.notifications.needs_you),
        write: |s, v| set_bool(&mut s.notifications.needs_you, v),
    },
    Entry {
        key: "notifications.failed",
        category: Category::Notifications,
        label: "Failed",
        hint: Some("A terminal's command failed"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.notifications.failed),
        write: |s, v| set_bool(&mut s.notifications.failed, v),
    },
    Entry {
        key: "notifications.done",
        category: Category::Notifications,
        label: "Done",
        hint: Some("A terminal is done"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.notifications.done),
        write: |s, v| set_bool(&mut s.notifications.done, v),
    },
    Entry {
        key: "notifications.program",
        category: Category::Notifications,
        label: "Program notifications",
        hint: Some("Notifications a program in a terminal raises itself"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.notifications.program),
        write: |s, v| set_bool(&mut s.notifications.program, v),
    },
    Entry {
        key: "notifications.gone_quiet",
        category: Category::Notifications,
        label: "Gone quiet",
        hint: Some("A terminal went silent after busy output"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.notifications.gone_quiet),
        write: |s, v| set_bool(&mut s.notifications.gone_quiet, v),
    },
    Entry {
        key: "notifications.working",
        category: Category::Notifications,
        label: "Working",
        hint: Some("A terminal started working"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.notifications.working),
        write: |s, v| set_bool(&mut s.notifications.working, v),
    },
    Entry {
        key: "notifications.new_output",
        category: Category::Notifications,
        label: "New output",
        hint: Some("A terminal has new output"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.notifications.new_output),
        write: |s, v| set_bool(&mut s.notifications.new_output, v),
    },
    Entry {
        key: "tray.enabled",
        category: Category::Notifications,
        label: "Tray icon",
        hint: Some("Carries the count of terminals that need you"),
        kind: Kind::Switch,
        applies: Applies::Now,
        previews: false,
        read: |s| SettingValue::Bool(s.tray.enabled),
        write: |s, v| set_bool(&mut s.tray.enabled, v),
    },
];

#[cfg(test)]
mod tests;
