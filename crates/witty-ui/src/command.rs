//! What a user can ask for ([`Command`]), the table of built-in commands
//! ([`CommandId`], [`CommandSpec`]), what the window tells the table, the
//! menus and the palette ([`WindowFacts`]), and the rules about moving tabs
//! and panes that the table and the app share. Pure data: no egui, no I/O.
//!
//! The table's parts are modules: `specs` holds the table of built-in
//! commands, `kind` the one exhaustive match over [`Command`] that sorts them
//! into groups, `close` what a close asks, `rules` the rules its
//! rows share, and `fixed_keys` the keys no action binds.

use witty_config::{Action, Chord, Profile, TabPosition, TabStyle, WindowMode};
use witty_core::FocusDir;
use witty_protocol::{
    LayoutNode, SessionId, SessionView, SplitDir, TabId, TabView, TerminalId, WorkspaceId,
};

use crate::menus::mode::ChordKeys;

mod close;
mod fixed_keys;
mod kind;
mod rules;
mod specs;

pub(crate) use close::CloseQuestion;
#[cfg(test)]
pub use fixed_keys::OVERVIEW_KEYS;
pub use fixed_keys::{FIXED_KEYS, FixedKeys};
pub use kind::{CommandKind, LaunchCommand, WorkspaceCommand};
pub use rules::ONLY_ONE_TAB;
#[cfg(test)]
pub use specs::command_for_action;
pub use specs::{CommandId, CommandSpec, Offer};

/// Something the user asked for through a menu, the tab bar or a shortcut.
///
/// A tab command names its tab by [`TabId`], not by position: built from a
/// menu or a drag and run a frame later, it acts on the same tab even if
/// the tabs moved in between, and on none if the tab is gone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    /// Open a tab with the default profile (in the keyboard's terminal's
    /// folder when the profile starts in the current folder).
    NewTab,
    /// Open Git for this terminal, or pick a local worktree.
    OpenGit(Option<TerminalId>),
    /// Open a dedicated File Tree tab for the current repository.
    FileBrowser(Option<TerminalId>),
    /// Open a tab with the profile at this index of the settings' profiles.
    NewTabWith(usize),
    /// Open a window on a new workspace (its tab in the keyboard's
    /// terminal's folder).
    NewWindow,
    /// Split a terminal: a shell in the same place (`profiles::split_launch`).
    Split(TerminalId, SplitDir),
    /// Split a terminal with the profile at this index of the settings' profiles.
    SplitWith(TerminalId, SplitDir, usize),
    /// Close a terminal (asks first if a program is running in it).
    CloseTerminal(TerminalId),
    /// Open or close the Overview in this window (no round trip to the
    /// server).
    OpenOverview,
    /// Manage workspace folders across windows.
    WorkspaceManager,
    /// Show every conversation between agents.
    AgentMessages,
    /// Detach and close this window; the workspace keeps running.
    CloseWindow,
    /// End every terminal and stop the server.
    QuitAll,
    /// Copy the selection.
    Copy,
    /// Paste the clipboard into a terminal.
    Paste(TerminalId),
    /// Paste the clipboard into a terminal with its control characters kept.
    PasteRaw(TerminalId),
    /// Select everything in a terminal, scrollback included.
    SelectAll(TerminalId),
    /// Open the search bar on a terminal.
    Find(TerminalId),
    /// Turn select mode on in a terminal (keyboard select-and-copy).
    SelectMode(TerminalId),
    /// Label visible links and tokens to copy or open.
    QuickSelect(TerminalId),
    /// Move to the previous shell prompt.
    PreviousPrompt(TerminalId),
    /// Move to the previous command that failed.
    PreviousFailedCommand(TerminalId),
    /// Move to the next shell prompt.
    NextPrompt(TerminalId),
    /// Scroll the current command to the top.
    ScrollCommandToTop(TerminalId),
    /// Select the current command’s output.
    SelectCommandOutput(TerminalId),
    /// Copy the last command’s output.
    CopyLastOutput(TerminalId),
    /// Font size up.
    FontBigger,
    /// Font size down.
    FontSmaller,
    /// Font size back to the configured one.
    FontReset,
    /// Write this window's font size to the config file as the default.
    SaveFontSize,
    /// Change how the tab bar handles overflow.
    SetTabStyle(TabStyle),
    /// Put the tab bar at the top or the bottom of the window.
    SetTabPosition(TabPosition),
    /// Reopen a recently closed session (asking first whether to run its
    /// last command again, when it has one).
    ReopenClosed(SessionId),
    /// Activate a tab.
    SelectTab(TabId),
    /// Move a tab to a position in its workspace's tabs.
    MoveTab {
        /// The tab.
        tab: TabId,
        /// Its new index.
        to: usize,
    },
    /// Close a tab (asks first if a program is running in it).
    CloseTab(TabId),
    /// Close every tab but this one.
    CloseOtherTabs(TabId),
    /// Start renaming a tab.
    RenameTab(TabId),
    /// Open the command palette.
    OpenPalette,
    /// Open the settings (a notice says where the file is, until the
    /// settings window exists).
    OpenSettings,
    /// Show or hide the scratch terminal.
    ToggleScratch,
    /// Turn the scratch terminal into a tab.
    PromoteScratch,
    /// Choose recipients in the current tab or end an active broadcast.
    BroadcastInput,
    /// Choose a second member in this tab.
    StackWith(TerminalId),
    /// Set the presentation of a pane.
    ArrangePane(TerminalId, witty_protocol::PaneAction),
    /// Fill this window with one pane, or restore the split.
    ZoomPane(TerminalId),
    /// Move a pane out of its split into a new tab after its own.
    PromotePane(TerminalId),
    /// Move a tab into a new window (with one tab, a notice says so
    /// instead).
    MoveTabToNewWindow(TabId),
    /// Enter resize mode: arrows move the focused pane's edges.
    ResizeMode,
    /// Move the focused pane's edge one cell this way.
    Resize(FocusDir),
    /// Show the list of keyboard shortcuts.
    ShowShortcuts,
    /// Open the user guides in the browser.
    OpenUserGuides,
    /// Show the Tab markers legend.
    ShowTabMarkers,
    /// Show the About dialog.
    ShowAbout,
    /// Start a new workspace: in switcher mode this window shows it, in
    /// window mode a new window opens for it.
    NewWorkspace,
    /// Save the current terminal layout as a named template.
    SaveLayout,
    /// Open a reviewed layout in a fresh workspace.
    OpenLayout,
    /// Start renaming this window's workspace.
    RenameWorkspace,
    /// Ask, then end this workspace and every terminal in it.
    EndWorkspace(WorkspaceId),
    /// Show this workspace: in switcher mode here, in window mode in its own
    /// window.
    OpenWorkspace(WorkspaceId),
    /// Transfer a workspace here or to a new window.
    MoveWorkspace(WorkspaceId, bool),
    /// Move a tab to a workspace, including the final tab.
    MoveTabToWorkspace(TabId, WorkspaceChoice),
    /// Move a pane to a workspace (the workspace's only terminal: a notice
    /// says so instead).
    MovePaneToWorkspace(TerminalId, WorkspaceChoice),
    /// Show or hide a terminal's activity panel (in this window only).
    ToggleActivityPanel(TerminalId),
    /// Move pane focus this way (not while the scratch terminal has the
    /// keyboard).
    FocusPane(TerminalId),
    /// Swap two panes of this tab, preserving focus by terminal ID.
    SwapPanes(TabId, TerminalId, TerminalId),
    /// Go to the next tab (`forward`) or the previous one, wrapping round.
    CycleTab {
        /// Next, not previous.
        forward: bool,
    },
    /// Scroll a terminal one page.
    ScrollPage {
        /// The terminal.
        term: TerminalId,
        /// Up (back into history), not down.
        up: bool,
    },
    /// Enter menu mode, or leave it.
    ToggleMenuMode,
    /// Turn Witty mode on or off.
    ToggleWittyMode,
}

/// Where a tab or pane moved from a menu goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceChoice {
    /// This workspace.
    Existing(WorkspaceId),
    /// A new workspace.
    New,
}

/// What the menus and the palette need to know about the window.
///
/// The window's own facts aim at its focused pane and active tab. A context
/// menu's are the same struct aimed at what was clicked: a pane's make it
/// `focused` and `key_target`, a tab's make it `active_tab` (and its focused
/// terminal `focused`), the scratch terminal's give it the keyboard.
#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts the menus read about the window, not one state"
)]
pub struct WindowFacts<'a> {
    /// The focused pane, if any (what splits act on; a pane's or a tab's
    /// context menu: the pane clicked, or the tab's focused terminal).
    pub focused: Option<TerminalId>,
    /// The terminal the keyboard drives: the scratch terminal when it has
    /// focus, else the focused pane (what Close Pane, Paste and Select All
    /// act on).
    pub key_target: Option<TerminalId>,
    /// Local home directory for paths in tab and session labels.
    pub home: Option<&'a str>,
    /// Recently closed sessions, newest first.
    pub closed: &'a [SessionView],
    /// The current tab position.
    pub tab_position: TabPosition,
    /// Whether there is a selection to copy.
    pub has_selection: bool,
    /// Whether the terminal with keyboard focus takes ordinary mouse drags.
    pub mouse_reporting: bool,
    /// The active tab, if any: what the tab commands act on (a tab's
    /// context menu: the tab clicked).
    pub active_tab: Option<TabId>,
    /// The workspace's tabs, in order (Go to Tab lists them).
    pub tabs: &'a [TabView],
    /// Whether the workspace has a scratch terminal (shown or hidden).
    pub has_scratch: bool,
    /// The shortcut bindings, for the labels.
    pub bindings: &'a [(Chord, Action)],
    /// The configured profiles, for New Tab with Profile.
    pub profiles: &'a [Profile],
    /// The profiles' shortcuts (chord, profile index), for the labels.
    pub profile_bindings: &'a [(Chord, usize)],
    /// Every workspace, as the switcher lists them.
    pub workspaces: &'a [SwitcherEntry],
    /// Whether the focused pane is its workspace's only terminal (it cannot
    /// be moved to another workspace).
    pub focused_alone: bool,
    /// Whether the focused pane is its tab's only terminal (it cannot be
    /// promoted to a tab).
    pub focused_alone_in_tab: bool,
    /// Full split rectangles for directional actions, including panes hidden by zoom.
    pub split_rects: &'a [(witty_core::TerminalId, witty_core::Rect)],
    /// The focused pane's activity panel.
    pub activity_panel: PanelItem,
    /// Whether the window shows a workspace (a window showing only the
    /// Overview has none: what acts on a workspace is disabled there).
    pub has_workspace: bool,
    /// The window mode: single window mode hides the entries that open
    /// another window (see `opens_windows`).
    pub window_mode: WindowMode,
    /// The workspace the window shows, if any.
    pub workspace: Option<WorkspaceId>,
    /// Whether the shown scratch terminal has the keyboard (then
    /// `key_target` is the scratch terminal, not a pane).
    pub scratch_has_keyboard: bool,
    /// Whether Witty mode is on (app-wide).
    pub witty_mode: bool,
    /// The chord modifiers that open menus (`[menus] chord_modifiers`).
    pub chords: ChordKeys,
}

#[cfg(test)]
impl WindowFacts<'static> {
    /// A window with no workspace, no focus and nothing listed, for tests to
    /// build on with struct update syntax.
    pub(crate) fn empty() -> Self {
        Self {
            focused: None,
            key_target: None,
            home: None,
            closed: &[],
            tab_position: TabPosition::default(),
            has_selection: false,
            mouse_reporting: false,
            active_tab: None,
            tabs: &[],
            has_scratch: false,
            bindings: &[],
            profiles: &[],
            profile_bindings: &[],
            workspaces: &[],
            focused_alone: false,
            focused_alone_in_tab: false,
            split_rects: &[],
            activity_panel: PanelItem::default(),
            has_workspace: false,
            window_mode: WindowMode::default(),
            workspace: None,
            scratch_has_keyboard: false,
            witty_mode: false,
            chords: ChordKeys::NONE,
        }
    }
}

impl WindowFacts<'_> {
    /// Move Tab to Workspace takes the active tab, including the last one.
    #[must_use]
    pub fn movable_tab(&self) -> Option<TabId> {
        self.active_tab.filter(|_| self.has_workspace)
    }

    /// The focused pane: needs the window's workspace view (`has_workspace`
    /// and `workspace`), a focused pane, and a pane that is not its
    /// workspace's only terminal (which cannot move). Move Pane to
    /// Workspace's subject.
    #[must_use]
    pub fn movable_pane(&self) -> Option<TerminalId> {
        self.focused
            .filter(|_| self.has_workspace && self.workspace.is_some() && !self.focused_alone)
    }

    /// The pane Split with Profile splits: the focused one, when the window
    /// shows a workspace. The bar, the pane menu and the palette share it.
    #[must_use]
    pub fn split_target(&self) -> Option<TerminalId> {
        self.focused.filter(|_| self.has_workspace)
    }

    /// Split the focused pane with the profile at `index` (the rows of Split
    /// with Profile, in the bar, the pane menu and the palette); `None` with
    /// no focused pane or no workspace. Always to the right.
    #[must_use]
    pub fn split_with_profile(&self, index: usize) -> Option<Command> {
        self.split_target()
            .map(|t| Command::SplitWith(t, witty_protocol::SplitDir::Right, index))
    }
}

/// A terminal's activity panel, as its menu item shows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PanelItem {
    /// The panel is open (the item is checked).
    pub open: bool,
    /// It is open, but the terminal is too narrow to show it.
    pub too_narrow: bool,
    /// Commands in a detected agent's panel. With no messages either, the menu bar button is hidden.
    pub agent_commands: usize,
    /// Messages a detected agent wrote or received.
    pub agent_messages: usize,
}

/// One workspace in the switcher, the Workspace menu and the palette.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitcherEntry {
    /// The workspace.
    pub id: WorkspaceId,
    /// Its name.
    pub name: String,
    /// This window shows it.
    pub here: bool,
    /// Another window shows it.
    pub elsewhere: bool,
    /// How many of its terminals need the user (muted ones do not count).
    pub needs_you: u32,
}

/// Whether a window in `mode` offers the entries that open another window
/// (New Window, Move to New Window, Move Tab to New Window): every mode but
/// single window mode, which hides them (ADR-0031).
#[must_use]
pub fn opens_windows(mode: WindowMode) -> bool {
    mode != WindowMode::Single
}

/// Whether a window with `tabs` has at most one: its tab cannot move to a
/// new window or another workspace.
#[must_use]
pub fn only_tab(tabs: &[TabView]) -> bool {
    tabs.len() < 2
}

/// Where `tab` is in `tabs`, if it is there.
#[must_use]
pub fn tab_index(tabs: &[TabView], tab: TabId) -> Option<usize> {
    tabs.iter().position(|t| t.id == tab)
}

/// A workspace's only terminal cannot move out as a pane. Git tabs and
/// the scratch terminal do not count.
#[must_use]
pub fn only_terminal(tabs: &[TabView], term: TerminalId) -> bool {
    tabs.iter().flat_map(tab_terms).eq([term])
}

/// Whether `term` is its tab's only terminal (false for the scratch terminal
/// and unknown terminals, which are in no tab): it cannot be promoted to a tab.
#[must_use]
pub fn alone_in_tab(tabs: &[TabView], term: TerminalId) -> bool {
    tabs.iter()
        .find(|tab| tab_terms(tab).any(|t| t == term))
        .is_some_and(|tab| tab_terms(tab).count() == 1)
}

/// The terminal ids of a tab.
pub fn tab_terms(tab: &TabView) -> impl Iterator<Item = TerminalId> + '_ {
    tab.nodes().iter().filter_map(|n| match n {
        LayoutNode::Leaf(t) => Some(*t),
        LayoutNode::Split { .. } => None,
    })
}

#[cfg(test)]
mod tests;
