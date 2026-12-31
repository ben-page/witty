//! Each table and top-level value with its default and its own check, the
//! root [`Settings`], and the whole-file rules that tie keys together.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use witty_core::messaging::DEFAULT_PAUSE_AFTER;

use super::color::ColorScheme;
use super::features::{FontFeature, MAX_FONT_FEATURES};
use super::problem::Problem;
use crate::schema::clipboard::ClipboardSettings;
use crate::schema::keys;
use crate::schema::links::LinksSettings;
use crate::schema::notifications::{NotificationSettings, TraySettings};
use crate::schema::panes::PaneSettings;
use crate::schema::paste::PasteSettings;
use crate::schema::profiles::{self, Installed, Profile, builtin_profiles};
use crate::schema::selection::SelectionSettings;

/// The rules a table's values keep by themselves. Every table has its own
/// check: the loader runs it on the table alone, and [`Settings::problems`]
/// runs every key's check and then the cross-key rules.
pub(crate) trait Check {
    /// Every rule the value breaks, each placed below its top-level key. The
    /// default, for a table whose types are its only rules: none.
    fn problems(&self) -> Vec<Problem> {
        Vec::new()
    }
}

/// Why a font family name breaks the limits of one [`FontSettings::fallbacks`]
/// entry (1 to [`MAX_FONT_FALLBACK_BYTES`] bytes, no NUL); `what` names it.
fn font_name_problem(what: &str, name: &str) -> Option<String> {
    if name.is_empty() {
        Some(format!("{what} is empty"))
    } else if name.len() > MAX_FONT_FALLBACK_BYTES {
        Some(format!(
            "{what} is longer than {MAX_FONT_FALLBACK_BYTES} bytes"
        ))
    } else if name.contains('\0') {
        Some(format!("{what} contains a NUL"))
    } else {
        None
    }
}

/// Font selection.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct FontSettings {
    /// Terminal font family, at most [`MAX_FONT_FALLBACK_BYTES`] bytes with no NUL.
    /// Empty or unset selects the bundled [`FontSettings::DEFAULT_FAMILY`].
    pub family: Option<String>,
    /// Size in pixels (4.0 to 200.0). Default 14.0.
    pub size_px: f32,
    /// Families tried in order for a cell the primary family cannot draw, before the
    /// platform's own fallback. At most [`MAX_FONT_FALLBACKS`] names, each 1 to
    /// [`MAX_FONT_FALLBACK_BYTES`] bytes with no NUL. A family that is not installed is
    /// skipped. Default empty.
    pub fallbacks: Vec<String>,
    /// Programming ligatures: runs of 2 to 16 ASCII punctuation cells with one style (`->`,
    /// `=>`, `!=`) are drawn joined when the font has a ligature for them. Default off.
    pub ligatures: bool,
    /// OpenType features for the primary family, each as [`FontFeature::parse`] reads it, in order (a
    /// later one wins). At most [`MAX_FONT_FEATURES`]. Never applied to a fallback: a font gives its
    /// `cvNN` and `ssNN` tags its own meanings. Default empty.
    pub features: Vec<String>,
}

/// The smallest `[font] size_px` the loader accepts.
pub(crate) const MIN_FONT_SIZE: f64 = 4.0;
/// The largest `[font] size_px` the loader accepts.
pub(crate) const MAX_FONT_SIZE: f64 = 200.0;
/// The interface's default text size, in logical pixels.
pub const DEFAULT_UI_FONT_SIZE: f32 = 13.5;
/// Smallest accepted [`Settings::ui_font_size_px`].
pub(crate) const MIN_UI_FONT_SIZE: f64 = 10.0;
/// Largest accepted [`Settings::ui_font_size_px`]: the dialogs still fit a window of the default size.
pub(crate) const MAX_UI_FONT_SIZE: f64 = 24.0;

/// Most entries in [`FontSettings::fallbacks`].
pub const MAX_FONT_FALLBACKS: usize = 16;
/// Longest [`FontSettings::fallbacks`] entry, in bytes.
pub const MAX_FONT_FALLBACK_BYTES: usize = 128;

impl FontSettings {
    /// The bundled terminal family, including Nerd Font symbols.
    pub const DEFAULT_FAMILY: &'static str = "Monaspace Neon NF";

    /// The [`features`](Self::features) that parse, in order. Loaded settings hold no other.
    pub fn font_features(&self) -> impl Iterator<Item = FontFeature> + '_ {
        self.features
            .iter()
            .filter_map(|f| FontFeature::parse(f).ok())
    }
}

impl Default for FontSettings {
    fn default() -> Self {
        Self {
            family: None,
            size_px: 14.0,
            fallbacks: Vec::new(),
            ligatures: false,
            features: Vec::new(),
        }
    }
}

impl Check for FontSettings {
    /// The size range, the family name's limits, and the fallback and feature lists'.
    fn problems(&self) -> Vec<Problem> {
        let mut out = Vec::new();
        if !(MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&f64::from(self.size_px)) {
            out.push(
                Problem::new(format!(
                    "font.size_px {} is out of range {MIN_FONT_SIZE:?}..={MAX_FONT_SIZE:?}",
                    self.size_px
                ))
                .at("size_px"),
            );
        }
        // An empty family is unset, as `None` is.
        if let Some(family) = self.family.as_deref().filter(|f| !f.is_empty())
            && let Some(why) = font_name_problem("font.family", family)
        {
            out.push(Problem::new(why).at("family"));
        }
        if self.fallbacks.len() > MAX_FONT_FALLBACKS {
            out.push(
                Problem::new(format!(
                    "font.fallbacks has {} entries; at most {MAX_FONT_FALLBACKS} are allowed",
                    self.fallbacks.len()
                ))
                .at("fallbacks"),
            );
        }
        for (i, name) in self.fallbacks.iter().enumerate() {
            if let Some(why) = font_name_problem(&format!("font.fallbacks[{i}]"), name) {
                out.push(Problem::new(why).at("fallbacks").at(i));
            }
        }
        if self.features.len() > MAX_FONT_FEATURES {
            out.push(
                Problem::new(format!(
                    "font.features has {} entries; at most {MAX_FONT_FEATURES} are allowed",
                    self.features.len()
                ))
                .at("features"),
            );
        }
        for (i, text) in self.features.iter().enumerate() {
            if let Err(why) = FontFeature::parse(text) {
                let why = format!("font.features[{i}]: {why}");
                out.push(Problem::new(why).at("features").at(i));
            }
        }
        out
    }
}

/// A choice value's spelling in the file: what serde writes for it (its
/// `rename_all`). serde is the source of every choice enum's file values; the
/// catalogue's `Kind::Choice` lists are tied to it both ways by tests
/// (`choices_match_the_loader`, `a_setting_change_writes_the_catalogue_spelling`).
pub(crate) fn spelling<T: Serialize>(value: T) -> String {
    // A unit enum always serializes to a string, so the fallback never runs;
    // `choices_match_the_loader` reads every choice back to prove it.
    toml::Value::try_from(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// How the tab bar behaves when tabs overflow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum TabStyle {
    /// Tabs wrap onto further rows (default).
    #[default]
    Wrap,
    /// Tabs scroll horizontally.
    Scroll,
}

/// Which edge of the window holds the tab bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum TabPosition {
    /// Above the panes (default).
    #[default]
    Top,
    /// Below the panes.
    Bottom,
}

/// The narrowest longest tab ([`TabSettings::max_width_px`]) the loader
/// accepts, in points. With a repo dot it leaves 42 points for the
/// title and optional agent icon.
pub const TAB_MAX_WIDTH_MIN: f32 = 119.0;
/// The widest longest tab ([`TabSettings::max_width_px`]) the loader accepts,
/// in points.
pub const TAB_MAX_WIDTH_MAX: f32 = 1200.0;
/// The default longest tab, in points. With a repo dot it leaves 448
/// points for the title, optional agent icon and branch.
pub const TAB_MAX_WIDTH_DEFAULT: f32 = 525.0;

/// How a tab shows that its focused terminal is inside a git repo, in the
/// repo's tint; a tab outside a repo draws no marker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum RepoMarker {
    /// A small dot just before the tab's close button (default).
    #[default]
    Dot,
    /// A line along the inside of the tab's bottom edge.
    Underline,
}

/// Tab bar settings.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct TabSettings {
    /// Overflow behaviour.
    pub style: TabStyle,
    /// Which edge of the window holds the bar.
    pub position: TabPosition,
    /// Preferred maximum in points, including padding, markers, title and
    /// branch label ([`TAB_MAX_WIDTH_MIN`]..=[`TAB_MAX_WIDTH_MAX`]). A longer
    /// title ends in "…". Wrapped rows may grow to fill the bar. Default [`TAB_MAX_WIDTH_DEFAULT`].
    pub max_width_px: f32,
    /// Whether a plain vertical wheel notch over the tab bar selects the
    /// next or previous tab, stopping at the ends (default on). Shift+wheel
    /// or a sideways scroll still scrolls the bar.
    pub wheel_switches: bool,
    /// Show the focused terminal's agent icon before the tab title.
    pub show_agent_icons: bool,
    /// Show the Git branch link when the focused terminal runs an agent.
    pub show_agent_branches: bool,
    /// How a tab marks its git repo: a dot before the close button or an
    /// underline along its bottom edge (none outside a repo).
    pub repo_marker: RepoMarker,
}

impl Default for TabSettings {
    fn default() -> Self {
        Self {
            style: TabStyle::default(),
            position: TabPosition::default(),
            max_width_px: TAB_MAX_WIDTH_DEFAULT,
            wheel_switches: true,
            show_agent_icons: true,
            show_agent_branches: false,
            repo_marker: RepoMarker::default(),
        }
    }
}

impl Check for TabSettings {
    /// A longest tab outside [`TAB_MAX_WIDTH_MIN`]..=[`TAB_MAX_WIDTH_MAX`]
    /// (which also rules out NaN and the infinities).
    fn problems(&self) -> Vec<Problem> {
        if (TAB_MAX_WIDTH_MIN..=TAB_MAX_WIDTH_MAX).contains(&self.max_width_px) {
            return Vec::new();
        }
        vec![
            Problem::new(format!(
                "tabs.max_width_px {} is out of range {TAB_MAX_WIDTH_MIN:?}..={TAB_MAX_WIDTH_MAX:?}",
                self.max_width_px
            ))
            .at("max_width_px"),
        ]
    }
}

/// Keyboard settings (`[keyboard]`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct KeyboardSettings {
    /// Whether programs in terminals may turn on the kitty keyboard protocol
    /// (`CSI > flags u`) and ask for its flags (`CSI ? u`). Off, the terminal
    /// ignores both and keys arrive as legacy xterm sequences. The server follows
    /// the file while it runs; a change applies to terminals started after it. Default true.
    pub kitty_protocol: bool,
    /// Whether the window accepts input-method (IME) composition. The client
    /// reads it and applies a change live. Default true.
    pub ime: bool,
}

impl Default for KeyboardSettings {
    fn default() -> Self {
        Self {
            kitty_protocol: true,
            ime: true,
        }
    }
}

impl Check for KeyboardSettings {}

/// The cursor's shape when the program running in the terminal chose none.
/// There is no blinking style: a blinking cursor would wake the window twice a
/// second while idle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum CursorStyle {
    /// A filled block (default).
    #[default]
    Block,
    /// A vertical bar at the cell's left edge.
    Beam,
    /// A line along the cell's bottom.
    Underline,
}

/// Cursor settings.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct CursorSettings {
    /// The shape drawn until the program sets one (a program's own choice,
    /// such as vim's beam in insert mode, wins).
    pub style: CursorStyle,
}

impl Check for CursorSettings {}

/// The lowest `[window] opacity`: below this the window is hard to find. An
/// `f64`, so it is exactly the file's `0.1`; the loaded `f32` is widened to
/// compare (0.1f32 widens to just above 0.1, so a file's 0.1 loads).
pub(crate) const MIN_OPACITY: f64 = 0.1;
/// The highest `[window] opacity`: fully opaque.
pub(crate) const MAX_OPACITY: f64 = 1.0;

/// Window settings.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct WindowSettings {
    /// How opaque the terminal's default background is, from 0.1 to 1.0.
    /// Cells with a background of their own, and the chrome, stay opaque.
    /// Default 1.0.
    pub opacity: f32,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self { opacity: 1.0 }
    }
}

impl Check for WindowSettings {
    /// An opacity outside [`MIN_OPACITY`]..=[`MAX_OPACITY`] (which also rules out NaN).
    fn problems(&self) -> Vec<Problem> {
        if (MIN_OPACITY..=MAX_OPACITY).contains(&f64::from(self.opacity)) {
            return Vec::new();
        }
        vec![
            Problem::new(format!(
                "window.opacity {} is out of range {MIN_OPACITY:?}..={MAX_OPACITY:?}",
                self.opacity
            ))
            .at("opacity"),
        ]
    }
}

/// A modifier that, held with a top menu's letter, opens that menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ChordModifier {
    /// Ctrl plus the letter.
    Ctrl,
    /// Alt plus the letter.
    Alt,
}

impl ChordModifier {
    /// The modifier as the file spells it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Ctrl => "ctrl",
            Self::Alt => "alt",
        }
    }
}

/// When the menu bar shows each menu's letter.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum MenuHints {
    /// The letters show while Witty mode is on and a chord modifier is held.
    #[default]
    Always,
    /// The letters show only in menus opened from the keyboard.
    Never,
}

/// Which edge of the window holds the menu bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum MenuPosition {
    /// The window's top strip; menus open downward (default).
    #[default]
    Top,
    /// The window's bottom strip, below a bottom tab bar; menus open upward.
    Bottom,
}

/// How the menu bar is reached and placed. The `menu_mode`
/// shortcut, when bound, always works; these add the Alt key's ways in and
/// the menu chords.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct MenuSettings {
    /// A lone Alt tap (pressed and released with nothing else between)
    /// enters menu mode. Default `true`.
    pub alt_tap: bool,
    /// The modifiers that, held with a top menu's letter, open that menu
    /// (menu chords). Default Ctrl and Alt; empty turns the chords off.
    pub chord_modifiers: Vec<ChordModifier>,
    /// When the bar shows menu letters. Default [`MenuHints::Always`].
    pub hints: MenuHints,
    /// Which edge of the window holds the bar. Default [`MenuPosition::Top`].
    pub position: MenuPosition,
}

impl MenuSettings {
    /// Whether `m` plus a top menu's letter opens that menu.
    #[must_use]
    pub fn has_chord_modifier(&self, m: ChordModifier) -> bool {
        self.chord_modifiers.contains(&m)
    }
}

impl Default for MenuSettings {
    fn default() -> Self {
        Self {
            alt_tap: true,
            chord_modifiers: vec![ChordModifier::Ctrl, ChordModifier::Alt],
            hints: MenuHints::Always,
            position: MenuPosition::Top,
        }
    }
}

impl Check for MenuSettings {
    /// A modifier listed twice.
    fn problems(&self) -> Vec<Problem> {
        [ChordModifier::Ctrl, ChordModifier::Alt]
            .into_iter()
            .filter(|m| self.chord_modifiers.iter().filter(|x| *x == m).count() > 1)
            .map(|m| {
                Problem::new(format!("chord_modifiers lists {} twice", m.name()))
                    .at("chord_modifiers")
            })
            .collect()
    }
}

/// Shell integration (prompt marks injected into launched shells).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ShellIntegrationSettings {
    /// Whether launched shells get integration scripts. Default `true`.
    pub enabled: bool,
}

impl Default for ShellIntegrationSettings {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Check for ShellIntegrationSettings {}

/// Where "new terminal" puts the terminal it opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum NewTerminal {
    /// A new tab in the current window (default).
    #[default]
    Tab,
    /// A new window.
    Window,
}

/// How a window shows workspaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum WindowMode {
    /// Each window shows one workspace.
    Window,
    /// Freeform windows can each hold several workspaces.
    #[default]
    Switcher,
    /// A window switches between workspaces, and nothing opens a second
    /// window: every open switches the window used instead.
    Single,
}

impl WindowMode {
    /// Whether a window switches between workspaces (it has the workspace
    /// switcher): [`Switcher`](Self::Switcher) and [`Single`](Self::Single).
    #[must_use]
    pub fn switches(self) -> bool {
        match self {
            Self::Window => false,
            Self::Switcher | Self::Single => true,
        }
    }
}

/// Workspace settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct WorkspaceSettings {
    /// How a window shows workspaces. Default [`WindowMode::Switcher`].
    pub window_mode: WindowMode,
    /// Hide the tab bar picker when the window has only one workspace.
    pub hide_single_switcher: bool,
    /// Whether a terminal entering a git repository gets a workspace per
    /// repository. Default `false`.
    pub auto_per_repo: bool,
}

impl Check for WorkspaceSettings {}

/// Status thresholds for the attention state shown on tabs, in seconds (each
/// 1..=86,400).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct StatusSettings {
    /// A foreground command running this long counts as working. Default 10.
    pub long_running_secs: u32,
    /// Silence this long after a busy spell is "gone quiet". Default 30.
    pub quiet_after_secs: u32,
    /// Output must have flowed this long before silence counts as "gone
    /// quiet". Default 2.
    pub busy_min_secs: u32,
}

impl Default for StatusSettings {
    fn default() -> Self {
        Self {
            long_running_secs: 10,
            quiet_after_secs: 30,
            busy_min_secs: 2,
        }
    }
}

/// Largest status threshold, in seconds (one day).
pub(crate) const MAX_STATUS_SECS: u32 = 86_400;

impl Check for StatusSettings {
    /// Each threshold outside 1..=[`MAX_STATUS_SECS`].
    fn problems(&self) -> Vec<Problem> {
        [
            ("long_running_secs", self.long_running_secs),
            ("quiet_after_secs", self.quiet_after_secs),
            ("busy_min_secs", self.busy_min_secs),
        ]
        .into_iter()
        .filter(|(_, v)| !(1..=MAX_STATUS_SECS).contains(v))
        .map(|(key, v)| {
            Problem::new(format!(
                "status.{key} {v} is out of range 1..={MAX_STATUS_SECS}"
            ))
            .at(key)
        })
        .collect()
    }
}

/// Messages between agents (`[agent_messages]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct AgentMessagesSettings {
    /// How many messages two agents exchange without the user before Witty asks whether they may go on
    /// (1..=50). Default 6.
    pub pause_after: u8,
}

impl Default for AgentMessagesSettings {
    fn default() -> Self {
        Self {
            pause_after: DEFAULT_PAUSE_AFTER,
        }
    }
}

/// Largest `[agent_messages] pause_after`.
pub(crate) const MAX_PAUSE_AFTER: u8 = 50;

impl Check for AgentMessagesSettings {
    /// `pause_after` outside 1..=[`MAX_PAUSE_AFTER`].
    fn problems(&self) -> Vec<Problem> {
        if (1..=MAX_PAUSE_AFTER).contains(&self.pause_after) {
            return Vec::new();
        }
        vec![
            Problem::new(format!(
                "agent_messages.pause_after {} is out of range 1..={MAX_PAUSE_AFTER}",
                self.pause_after
            ))
            .at("pause_after"),
        ]
    }
}

/// Which side of its terminal the activity panel sits on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PanelSide {
    /// Left of the terminal.
    Left,
    /// Right of the terminal (default).
    #[default]
    Right,
}

/// The narrowest activity panel the loader accepts, in points.
pub const ACTIVITY_PANEL_WIDTH_MIN: f32 = 160.0;
/// The widest activity panel the loader accepts, in points.
pub const ACTIVITY_PANEL_WIDTH_MAX: f32 = 1200.0;

/// How a particular agent opens its activity panel after its first command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PanelChoice {
    /// Follow the shared setting.
    Inherit,
    /// Open when the pane has room.
    Open,
    /// Leave closed.
    Closed,
}

/// The activity panel beside agent terminals (`[activity_panel]`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct ActivityPanelSettings {
    /// Which side of the terminal it sits on. Default right.
    pub side: PanelSide,
    /// Its width in points ([`ACTIVITY_PANEL_WIDTH_MIN`]..=[`ACTIVITY_PANEL_WIDTH_MAX`]). Default 360.0.
    pub width_px: f32,
    /// Default for agents without an explicit choice.
    pub open_for_agents: bool,
    /// Claude Code initially follows the shared setting.
    pub claude_code: PanelChoice,
    /// Codex starts closed to leave room for its own file preview.
    pub codex: PanelChoice,
    /// Antigravity initially follows the shared setting.
    pub antigravity: PanelChoice,
}

impl Default for ActivityPanelSettings {
    fn default() -> Self {
        Self {
            side: PanelSide::Right,
            width_px: 360.0,
            open_for_agents: false,
            claude_code: PanelChoice::Inherit,
            codex: PanelChoice::Closed,
            antigravity: PanelChoice::Inherit,
        }
    }
}

impl Check for ActivityPanelSettings {
    /// A width outside [`ACTIVITY_PANEL_WIDTH_MIN`]..=[`ACTIVITY_PANEL_WIDTH_MAX`] (which also rules out NaN).
    fn problems(&self) -> Vec<Problem> {
        if (ACTIVITY_PANEL_WIDTH_MIN..=ACTIVITY_PANEL_WIDTH_MAX).contains(&self.width_px) {
            return Vec::new();
        }
        vec![
            Problem::new(format!(
                "activity_panel.width_px {} is out of range \
                 {ACTIVITY_PANEL_WIDTH_MIN:?}..={ACTIVITY_PANEL_WIDTH_MAX:?}",
                self.width_px
            ))
            .at("width_px"),
        ]
    }
}

/// How the Overview lays out each row (`[overview] rows`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub enum RowLayout {
    /// One line per row when the list is wide enough, else two (default).
    #[default]
    Auto,
    /// Always one line per row.
    OneLine,
    /// Always two lines per row.
    TwoLine,
}

/// The Overview (`[overview]`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct OverviewSettings {
    /// One- or two-line rows. Default [`RowLayout::Auto`].
    pub rows: RowLayout,
}

impl Check for OverviewSettings {}

/// Which GPU a window asks for when it opens (`[gpu] power_preference`), on a
/// machine with more than one. The client maps it to the renderer's own
/// preference; `WGPU_POWER_PREF` in a window's environment, when set to a
/// value the renderer accepts, overrides it for that window. Windows the tray
/// opens inherit the environment of the launch that started the server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum PowerPreference {
    /// The low-power GPU, usually the integrated one (default).
    #[default]
    Low,
    /// The high-performance GPU, usually the discrete one.
    High,
    /// No preference: the first GPU the renderer finds, unranked, which can be
    /// a software renderer.
    None,
}

/// The GPU (`[gpu]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct GpuSettings {
    /// Which GPU a window asks for. Read when a window opens, so a change
    /// applies to windows opened after it. Default [`PowerPreference::Low`].
    pub power_preference: PowerPreference,
}

impl Check for GpuSettings {}

/// Key binding overrides: action name (`snake_case`) to chord (e.g. `"ctrl+shift+t"`).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(transparent)]
#[non_exhaustive]
pub struct KeyOverrides(pub BTreeMap<String, String>);

impl Check for KeyOverrides {
    /// Every reason `[keys]` does not resolve, each placed at the override it
    /// is about.
    fn problems(&self) -> Vec<Problem> {
        keys::binding_problems(self)
            .into_iter()
            .map(|p| Problem::new(p.message).at(p.action.as_str()))
            .collect()
    }
}

impl Check for NotificationSettings {}

impl Check for TraySettings {}

impl Check for PaneSettings {
    /// `unfocused_dim` outside its range.
    fn problems(&self) -> Vec<Problem> {
        self.unfocused_dim_problem()
            .map(|why| Problem::new(why).at("unfocused_dim"))
            .into_iter()
            .collect()
    }
}

impl Check for LinksSettings {
    /// An `editor` that is neither `"auto"` nor a usable template.
    fn problems(&self) -> Vec<Problem> {
        self.editor_problem()
            .map(|why| Problem::new(why).at("editor"))
            .into_iter()
            .collect()
    }
}

impl Check for SelectionSettings {
    /// Selection values must fit their requests. Invalid patterns disable the list.
    fn problems(&self) -> Vec<Problem> {
        self.word_chars_problem()
            .map(|why| Problem::new(why).at("word_chars"))
            .into_iter()
            .chain(
                (!self.quick_select_patterns.is_empty())
                    .then(|| witty_core::QuickPatterns::compile(&self.quick_select_patterns).err())
                    .flatten()
                    .map(|why| Problem::new(why).at("quick_select_patterns")),
            )
            .collect()
    }
}

impl Check for PasteSettings {
    /// `confirm_over_kib` above its cap.
    fn problems(&self) -> Vec<Problem> {
        self.confirm_over_kib_problem()
            .map(|why| Problem::new(why).at("confirm_over_kib"))
            .into_iter()
            .collect()
    }
}

impl Check for ClipboardSettings {}

/// All user settings. Every field is optional in the file; missing ones take
/// their defaults, and unknown keys are errors. [`load`](crate::load) reads each top-level
/// key by itself.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Settings {
    /// Font selection.
    pub font: FontSettings,
    /// Colors.
    pub colors: ColorScheme,
    /// Tab bar.
    pub tabs: TabSettings,
    /// Cursor.
    pub cursor: CursorSettings,
    /// Keyboard (`[keyboard]`).
    pub keyboard: KeyboardSettings,
    /// Scrollback history per terminal (at most 1,000,000). Default 10,000.
    pub scrollback_lines: usize,
    /// Start new terminals with Unicode grapheme clustering (mode 2027). Default off.
    pub grapheme_clustering: bool,
    /// Emoji font family, at most [`MAX_FONT_FALLBACK_BYTES`] bytes with no
    /// NUL. An empty name in the file loads as the default
    /// (`emoji_font_or_default`). Default `Noto Color Emoji`.
    pub emoji_font: String,
    /// Interface font family. Empty, unset or unavailable uses bundled Inter.
    pub ui_font: Option<String>,
    /// Interface text size in logical pixels, 10 to 24; rows, icons and spacing scale with it, terminal
    /// text does not. Default [`DEFAULT_UI_FONT_SIZE`].
    pub ui_font_size_px: f32,
    /// Key binding overrides.
    pub keys: KeyOverrides,
    /// Program and arguments to run instead of the login shell, within a
    /// profile command's caps: at most [`crate::MAX_PROFILE_ARGS`] entries,
    /// each at most [`crate::MAX_PROFILE_TEXT`] bytes with no NUL.
    pub shell: Option<Vec<String>>,
    /// Launchable profiles. A list in the file replaces the built-ins; it must
    /// not be empty. Before the server scan, only Shell is known.
    pub profiles: Vec<Profile>,
    /// Name of the profile a plain "new tab" uses; `None` selects the first.
    pub default_profile: Option<String>,
    /// Shell integration.
    pub shell_integration: ShellIntegrationSettings,
    /// Keyboard access to the menu bar.
    pub menus: MenuSettings,
    /// Window appearance.
    pub window: WindowSettings,
    /// Where "new terminal" opens. Default [`NewTerminal::Tab`].
    pub new_terminal: NewTerminal,
    /// Workspaces.
    pub workspaces: WorkspaceSettings,
    /// Status thresholds (`[status]`).
    pub status: StatusSettings,
    /// The activity panel (`[activity_panel]`).
    pub activity_panel: ActivityPanelSettings,
    /// The Overview (`[overview]`).
    pub overview: OverviewSettings,
    /// Which attention changes notify (`[notifications]`).
    pub notifications: NotificationSettings,
    /// The tray icon (`[tray]`).
    pub tray: TraySettings,
    /// The GPU a window asks for (`[gpu]`).
    pub gpu: GpuSettings,
    /// Selections (`[selection]`).
    pub selection: SelectionSettings,
    /// How panes are drawn (`[panes]`).
    pub panes: PaneSettings,
    /// Links (`[links]`).
    pub links: LinksSettings,
    /// Paste confirmation and trim (`[paste]`).
    pub paste: PasteSettings,
    /// What programs may do with the clipboard (`[clipboard]`).
    pub clipboard: ClipboardSettings,
    /// Messages between agents (`[agent_messages]`).
    pub agent_messages: AgentMessagesSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font: FontSettings::default(),
            colors: ColorScheme::default(),
            tabs: TabSettings::default(),
            cursor: CursorSettings::default(),
            keyboard: KeyboardSettings::default(),
            scrollback_lines: 10_000,
            grapheme_clustering: false,
            ui_font: None,
            ui_font_size_px: DEFAULT_UI_FONT_SIZE,
            emoji_font: DEFAULT_EMOJI_FONT.to_owned(),
            keys: KeyOverrides::default(),
            shell: None,
            profiles: builtin_profiles(&Installed::default()),
            default_profile: None,
            shell_integration: ShellIntegrationSettings::default(),
            menus: MenuSettings::default(),
            window: WindowSettings::default(),
            new_terminal: NewTerminal::default(),
            workspaces: WorkspaceSettings::default(),
            status: StatusSettings::default(),
            activity_panel: ActivityPanelSettings::default(),
            overview: OverviewSettings::default(),
            notifications: NotificationSettings::default(),
            tray: TraySettings::default(),
            gpu: GpuSettings::default(),
            selection: SelectionSettings::default(),
            panes: PaneSettings::default(),
            links: LinksSettings::default(),
            paste: PasteSettings::default(),
            clipboard: ClipboardSettings::default(),
            agent_messages: AgentMessagesSettings::default(),
        }
    }
}

/// Largest `scrollback_lines`.
pub(crate) const MAX_SCROLLBACK: usize = 1_000_000;

/// The bundled interface font.
pub(crate) const DEFAULT_UI_FONT: &str = "Inter";

/// The default and an empty name both reset the interface font.
pub(crate) fn ui_font_or_default(name: &str) -> Option<String> {
    (!name.is_empty() && name != DEFAULT_UI_FONT).then(|| name.to_owned())
}

/// The default `emoji_font`.
pub(crate) const DEFAULT_EMOJI_FONT: &str = "Noto Color Emoji";

/// A `font.family` name as the settings hold it: empty is `None`, unset
/// ([`FontSettings::family`] says what that selects). The loader and the
/// catalogue both set the family through it, so the file and the dialog
/// agree.
pub(crate) fn family_or_default(name: &str) -> Option<String> {
    (!name.is_empty()).then(|| name.to_owned())
}

/// An `emoji_font` name as the settings hold it: empty is
/// [`DEFAULT_EMOJI_FONT`]. The loader and the catalogue both set it through
/// this.
pub(crate) fn emoji_font_or_default(name: String) -> String {
    if name.is_empty() {
        DEFAULT_EMOJI_FONT.to_owned()
    } else {
        name
    }
}

/// A `[font]` table as the loader stores it: its family through
/// [`family_or_default`].
pub(super) fn tidy_font(mut font: FontSettings) -> FontSettings {
    font.family = font.family.as_deref().and_then(family_or_default);
    font
}

impl Settings {
    /// The strict check: the first rule any key breaks, or a whole-file rule.
    /// The loader's result always passes it.
    pub(super) fn validate(&self) -> Result<(), String> {
        match self.problems().into_iter().next() {
            Some((_, p)) => Err(p.message),
            None => Ok(()),
        }
    }

    /// Every rule each key's value breaks, with its top-level key (each key's
    /// own check, in field order), then the first whole-file rule broken.
    pub(super) fn problems(&self) -> Vec<(&'static str, Problem)> {
        // No `..`: a new field does not compile until it gets its check here.
        let Self {
            font,
            colors,
            tabs,
            cursor,
            keyboard,
            scrollback_lines,
            grapheme_clustering,
            ui_font,
            ui_font_size_px,
            emoji_font,
            keys,
            shell,
            profiles,
            default_profile,
            shell_integration,
            menus,
            window,
            new_terminal,
            workspaces,
            status,
            activity_panel,
            overview,
            notifications,
            tray,
            gpu,
            selection,
            panes,
            links,
            paste,
            clipboard,
            agent_messages,
        } = self;
        let mut out = Vec::new();
        let mut add = |key, ps: Vec<Problem>| out.extend(ps.into_iter().map(|p| (key, p)));
        add("font", font.problems());
        add("colors", colors.problems());
        add("tabs", tabs.problems());
        add("cursor", cursor.problems());
        add("keyboard", keyboard.problems());
        add("scrollback_lines", scrollback_problems(scrollback_lines));
        add("grapheme_clustering", no_rules(grapheme_clustering));
        add("ui_font", ui_font_problems(ui_font));
        add("ui_font_size_px", ui_font_size_problems(ui_font_size_px));
        add("emoji_font", emoji_font_problems(emoji_font));
        add("keys", keys.problems());
        add("shell", shell_problems(shell));
        add("profiles", crate::schema::profiles::problems(profiles));
        add("default_profile", no_rules(default_profile));
        add("shell_integration", shell_integration.problems());
        add("menus", menus.problems());
        add("window", window.problems());
        add("new_terminal", no_rules(new_terminal));
        add("workspaces", workspaces.problems());
        add("status", status.problems());
        add("activity_panel", activity_panel.problems());
        add("overview", overview.problems());
        add("notifications", notifications.problems());
        add("tray", tray.problems());
        add("gpu", gpu.problems());
        add("selection", selection.problems());
        add("panes", panes.problems());
        add("links", links.problems());
        add("paste", paste.problems());
        add("clipboard", clipboard.problems());
        add("agent_messages", agent_messages.problems());
        if let Some((pair, ps)) = Pair::ALL.iter().find_map(|r| {
            let ps = r.check(self);
            (!ps.is_empty()).then_some((r, ps))
        }) {
            out.extend(ps.into_iter().map(|p| (pair.keys().1.name(), p)));
        }
        out
    }

    /// Index into [`Settings::profiles`] of the default profile: the one named
    /// by `default_profile`, else the first.
    #[must_use]
    pub fn default_profile_index(&self) -> usize {
        self.default_profile
            .as_deref()
            .and_then(|name| self.profiles.iter().position(|p| p.name == name))
            .unwrap_or(0)
    }
}

/// `scrollback_lines` over [`MAX_SCROLLBACK`].
#[allow(clippy::trivially_copy_pass_by_ref)] // one shape for every key's rules
pub(super) fn scrollback_problems(lines: &usize) -> Vec<Problem> {
    if *lines <= MAX_SCROLLBACK {
        return Vec::new();
    }
    vec![Problem::new(format!(
        "scrollback_lines {lines} exceeds the maximum of {MAX_SCROLLBACK}"
    ))]
}

/// `ui_font_size_px` outside its range (NaN is).
#[allow(clippy::trivially_copy_pass_by_ref)] // one shape for every key's rules
pub(super) fn ui_font_size_problems(px: &f32) -> Vec<Problem> {
    if (MIN_UI_FONT_SIZE..=MAX_UI_FONT_SIZE).contains(&f64::from(*px)) {
        return Vec::new();
    }
    vec![Problem::new(format!(
        "ui_font_size_px {px} is out of range {MIN_UI_FONT_SIZE:?}..={MAX_UI_FONT_SIZE:?}"
    ))]
}

/// Apply the same family name limits to the interface font.
#[allow(clippy::ref_option)] // one shape for every key's rules
pub(super) fn ui_font_problems(name: &Option<String>) -> Vec<Problem> {
    name.as_deref()
        .filter(|n| !n.is_empty())
        .and_then(|n| font_name_problem("ui_font", n))
        .map(Problem::new)
        .into_iter()
        .collect()
}

/// A non-empty `emoji_font` outside one [`FontSettings::fallbacks`] entry's
/// limits. Empty means the default, as for `font.family`.
#[allow(clippy::ptr_arg)] // one shape for every key's rules
pub(super) fn emoji_font_problems(name: &String) -> Vec<Problem> {
    if name.is_empty() {
        return Vec::new();
    }
    font_name_problem("emoji_font", name)
        .map(Problem::new)
        .into_iter()
        .collect()
}

/// A `shell` that names no program, or breaks a profile command's caps.
#[allow(clippy::ref_option)] // one shape for every key's rules
pub(super) fn shell_problems(shell: &Option<Vec<String>>) -> Vec<Problem> {
    let Some(argv) = shell else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if argv.first().is_none_or(String::is_empty) {
        out.push(Problem::new("shell must name a program"));
    }
    out.extend(profiles::command_cap_problems("shell", argv));
    out
}

/// The keys a whole-file rule ties together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tied {
    Keys,
    Profiles,
    DefaultProfile,
    Menus,
}

impl Tied {
    pub(super) const ALL: [Self; 4] = [
        Self::Keys,
        Self::Profiles,
        Self::DefaultProfile,
        Self::Menus,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Keys => "keys",
            Self::Profiles => "profiles",
            Self::DefaultProfile => "default_profile",
            Self::Menus => "menus",
        }
    }
}

/// A whole-file rule: the second key must fit the first.
#[derive(Clone, Copy, Debug)]
pub(super) enum Pair {
    /// No profile shortcut takes an action's chord.
    Shortcuts,
    /// `default_profile` names a profile.
    DefaultProfile,
    /// No `[keys]` chord is a menu chord.
    MenusKeys,
    /// No profile shortcut is a menu chord.
    MenusProfiles,
}

impl Pair {
    pub(super) const ALL: [Self; 4] = [
        Self::Shortcuts,
        Self::DefaultProfile,
        Self::MenusKeys,
        Self::MenusProfiles,
    ];

    /// (the key fitted to, the key that must fit it).
    pub(super) fn keys(self) -> (Tied, Tied) {
        match self {
            Self::Shortcuts => (Tied::Keys, Tied::Profiles),
            Self::DefaultProfile => (Tied::Profiles, Tied::DefaultProfile),
            Self::MenusKeys => (Tied::Menus, Tied::Keys),
            Self::MenusProfiles => (Tied::Menus, Tied::Profiles),
        }
    }

    /// Every problem with the second key when it does not fit the first; empty
    /// when it fits. The second key's default always fits.
    pub(super) fn check(self, s: &Settings) -> Vec<Problem> {
        match self {
            Self::Shortcuts => {
                let bindings = keys::bindings(&s.keys).unwrap_or_else(|_| keys::default_bindings());
                profiles::clash(&s.profiles, &bindings)
            }
            Self::DefaultProfile => s
                .default_profile
                .as_deref()
                .filter(|name| !s.profiles.iter().any(|p| p.name == *name))
                .map(|name| Problem::new(format!("default_profile {name:?} names no profile")))
                .into_iter()
                .collect(),
            Self::MenusKeys => crate::schema::menu_chords::menu_clashes(&s.keys, &s.menus)
                .into_iter()
                .map(|(action, message)| Problem::new(message).at(action.as_str()))
                .collect(),
            Self::MenusProfiles => profiles::menu_clash(&s.profiles, &s.menus),
        }
    }
}

/// The check of a top-level value whose type is its only rule (`new_terminal`;
/// `default_profile`, whose one rule ties it to `profiles`).
pub(super) fn no_rules<T>(_: &T) -> Vec<Problem> {
    Vec::new()
}
