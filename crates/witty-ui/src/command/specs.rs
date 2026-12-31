//! The table of built-in commands: one [`CommandSpec`] per [`CommandId`],
//! giving the command's texts, its shortcut action, its menu letter, and
//! the rules for whether it is offered, what it acts on and why a shortcut
//! is refused. Shortcut dispatch reads it; so do the surfaces that list
//! commands.
//!
//! The rules read [`WindowFacts`] only. What needs a workspace resolves to
//! nothing in a window without one (#130); New Tab, New Window, New
//! Workspace and the rest that attach one in place, or need none, resolve
//! there too.

use witty_config::{Action, TabPosition, TabStyle};
use witty_core::FocusDir;
use witty_protocol::SplitDir;

use super::rules::{
    adjacent, arrange, copy_refusal, focus, go_to, in_workspace, keys, only_tab_refusal, opens,
    promotable_pane, swap, tab, tab_left, tab_right, tab_to_new_window,
};
use super::{Command, WindowFacts, only_tab};

/// What a command acts on now, or `None` when it cannot act.
type Resolve = fn(&WindowFacts<'_>) -> Option<Command>;

/// Whether a surface offers a command at all.
type Available = fn(&WindowFacts<'_>) -> bool;

/// The notice a refused shortcut shows.
type Refusal = fn(&WindowFacts<'_>) -> Option<&'static str>;

/// One built-in command: its texts, its shortcut action and its rules.
#[derive(Clone, Copy, Debug)]
pub struct CommandSpec {
    /// The command.
    pub id: CommandId,
    /// Its text in a menu ("Find…").
    pub label: &'static str,
    /// Its text in the palette and Help: the label without "…", unless
    /// written ("Open Settings" for "Settings…").
    pub name: &'static str,
    /// Its text in a context menu, where it differs from the label
    /// ("Close" for "Close Tab").
    pub short: Option<&'static str>,
    /// The action whose chord runs it.
    pub action: Action,
    /// Its menu letter, where the bar does not derive one.
    pub key: Option<char>,
    /// Whether it is offered at all (a setting, the window's kind). It never
    /// gates a chord.
    pub available: Available,
    /// The command with its target, or `None` when it cannot act now.
    pub resolve: Resolve,
    /// The notice a shortcut shows when `resolve` refuses, if any.
    pub refusal: Refusal,
}

/// `label` without a closing "…".
const fn without_ellipsis(label: &'static str) -> &'static str {
    if let [rest @ .., 0xE2, 0x80, 0xA6] = label.as_bytes() {
        // Cutting a whole three-byte character off the end leaves UTF-8.
        match core::str::from_utf8(rest) {
            Ok(name) => name,
            Err(_) => label,
        }
    } else {
        label
    }
}

impl CommandSpec {
    /// A command offered everywhere, refused silently, named by its label.
    const fn new(id: CommandId, label: &'static str, action: Action, resolve: Resolve) -> Self {
        Self {
            id,
            label,
            name: without_ellipsis(label),
            short: None,
            action,
            key: None,
            available: |_| true,
            resolve,
            refusal: |_| None,
        }
    }

    /// The palette and Help call it `name`.
    const fn named(self, name: &'static str) -> Self {
        Self { name, ..self }
    }

    /// A context menu calls it `short`.
    const fn short(self, short: &'static str) -> Self {
        Self {
            short: Some(short),
            ..self
        }
    }

    /// Its menu letter is `key`.
    const fn letter(self, key: char) -> Self {
        Self {
            key: Some(key),
            ..self
        }
    }

    /// It is offered only when `available` says so.
    const fn offered(self, available: Available) -> Self {
        Self { available, ..self }
    }

    /// A refused shortcut shows `refusal`'s notice.
    const fn refused(self, refusal: Refusal) -> Self {
        Self { refusal, ..self }
    }
}

/// The command `action`'s chord runs now, with its target; `None` when it
/// cannot act. An [`Action`] becomes a [`Command`] only through its spec
/// ([`CommandId::for_action`]).
#[cfg(test)]
#[must_use]
pub fn command_for_action(action: Action, facts: &WindowFacts<'_>) -> Option<Command> {
    CommandId::for_action(action).and_then(|id| (id.spec().resolve)(facts))
}

/// A command as a surface offers it in a window: its row of the table, and
/// what it runs now (`None`: the surface draws it disabled).
#[derive(Clone, Copy, Debug)]
pub struct Offer {
    /// The command's row of the table (its texts, its action, its letter).
    pub spec: &'static CommandSpec,
    /// What it runs now, with its target; `None` when it cannot act.
    pub command: Option<Command>,
}

impl CommandId {
    /// How every surface that lists commands (the bar, the context menus,
    /// the New button) offers this one in the window `facts` describes:
    /// `None` when it does not offer it at all (`available`), else its spec
    /// and what `resolve` gives (nothing: drawn disabled).
    #[must_use]
    pub fn offer(self, facts: &WindowFacts<'_>) -> Option<Offer> {
        let spec = self.spec();
        (spec.available)(facts).then(|| Offer {
            spec,
            command: (spec.resolve)(facts),
        })
    }

    /// The command `action`'s chord runs (the table's one spec naming it).
    #[must_use]
    pub fn for_action(action: Action) -> Option<CommandId> {
        CommandId::ALL
            .iter()
            .copied()
            .find(|id| id.spec().action == action)
    }
}

macro_rules! commands {
    ($($(#[$doc:meta])* $id:ident: $label:literal, $action:expr, $resolve:expr
        $(=> $($m:ident($arg:expr)),*)?;)*) => {
        /// A built-in command: one per row of the table (the lists the
        /// surfaces build, profiles, tabs, sessions and workspaces, are not).
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum CommandId {
            $($(#[$doc])* $id,)*
        }

        impl CommandId {
            /// Every built-in command, in the table's order.
            pub const ALL: &'static [CommandId] = &[$(CommandId::$id,)*];

            /// This command's row of the table.
            #[must_use]
            pub fn spec(self) -> &'static CommandSpec {
                match self {
                    $(CommandId::$id => const {
                        &CommandSpec::new(CommandId::$id, $label, $action, $resolve)
                            $($(.$m($arg))*)?
                    },)*
                }
            }
        }
    };
}

commands! {
    /// Open a tab.
    NewTab: "New Tab", Action::NewTab, |_| Some(Command::NewTab) =>
        letter('n');
    /// Open the Git client at the keyboard's terminal or pick a folder.
    OpenGit: "Git Client", Action::OpenGit, |f| in_workspace(f, Command::OpenGit(keys(f))) =>
        letter('g');
    /// Browse committed files in a new tab.
    FileBrowser: "File Browser", Action::FileBrowser, |f| in_workspace(f, Command::FileBrowser(keys(f))) =>
        letter('b');
    /// Open a window on a new workspace (single window mode: start one here).
    NewWindow: "New Window", Action::NewWindow, |_| Some(Command::NewWindow) =>
        offered(opens), letter('n');
    /// Close the keyboard's terminal.
    ClosePane: "Close Pane", Action::ClosePane, |f| keys(f).map(Command::CloseTerminal) =>
        short("Close"), letter('c');
    /// Split the focused pane side by side.
    SplitRight: "Split Right", Action::SplitRight,
        |f| focus(f).map(|t| Command::Split(t, SplitDir::Right)) =>
        letter('s');
    /// Split the focused pane top and bottom.
    SplitDown: "Split Down", Action::SplitDown,
        |f| focus(f).map(|t| Command::Split(t, SplitDir::Down)) =>
        letter('d');
    /// Focus the pane to the left.
    FocusLeft: "Focus Left", Action::FocusLeft,
        |f| adjacent(f,FocusDir::Left).map(Command::FocusPane) => letter('l');
    /// Focus the pane to the right.
    FocusRight: "Focus Right", Action::FocusRight,
        |f| adjacent(f,FocusDir::Right).map(Command::FocusPane) => letter('r');
    /// Focus the pane above.
    FocusUp: "Focus Up", Action::FocusUp,
        |f| adjacent(f,FocusDir::Up).map(Command::FocusPane) => letter('u');
    /// Focus the pane below.
    FocusDown: "Focus Down", Action::FocusDown,
        |f| adjacent(f,FocusDir::Down).map(Command::FocusPane) => letter('d');
    /// Go to the next tab.
    NextTab: "Next Tab", Action::NextTab,
        |f| (f.has_workspace && f.tabs.len() > 1).then_some(Command::CycleTab { forward: true });
    /// Go to the previous tab.
    PrevTab: "Previous Tab", Action::PrevTab,
        |f| (f.has_workspace && f.tabs.len() > 1).then_some(Command::CycleTab { forward: false });
    /// Copy the selection.
    Copy: "Copy", Action::Copy,
        |f| (f.has_workspace && f.has_selection).then_some(Command::Copy) =>
        refused(copy_refusal), letter('c');
    /// Paste into the keyboard's terminal.
    Paste: "Paste", Action::Paste, |f| keys(f).map(Command::Paste) =>
        letter('p');
    /// Paste the clipboard into the keyboard's terminal with its control characters kept.
    PasteRaw: "Paste Raw", Action::PasteRaw, |f| keys(f).map(Command::PasteRaw) =>
        letter('r');
    /// Scroll the keyboard's terminal a page up.
    ScrollPageUp: "Scroll Page Up", Action::ScrollPageUp,
        |f| keys(f).map(|term| Command::ScrollPage { term, up: true });
    /// Scroll the keyboard's terminal a page down.
    ScrollPageDown: "Scroll Page Down", Action::ScrollPageDown,
        |f| keys(f).map(|term| Command::ScrollPage { term, up: false });
    /// Font size up.
    FontBigger: "Font Bigger", Action::FontBigger, |_| Some(Command::FontBigger) =>
        letter('b');
    /// Font size down.
    FontSmaller: "Font Smaller", Action::FontSmaller, |_| Some(Command::FontSmaller) =>
        letter('s');
    /// Font size back to the configured one.
    FontReset: "Font Reset", Action::FontReset, |_| Some(Command::FontReset) =>
        letter('0');
    /// Write this window's font size to the config file as the default.
    SaveFontSize: "Save Font Size as Default", Action::SaveFontSize,
        |_| Some(Command::SaveFontSize) =>
        letter('d');
    /// Select all of the keyboard's terminal.
    SelectAll: "Select All", Action::SelectAll, |f| keys(f).map(Command::SelectAll) =>
        letter('a');
    /// Open the command palette.
    CommandPalette: "Command Palette…", Action::CommandPalette,
        |_| Some(Command::OpenPalette) =>
        letter('p');
    /// Open the settings.
    OpenSettings: "Settings…", Action::OpenSettings, |_| Some(Command::OpenSettings) =>
        named("Open Settings"), letter('s');
    /// Show or hide the scratch terminal.
    ToggleScratch: "Scratch Terminal", Action::ToggleScratch,
        |f| in_workspace(f, Command::ToggleScratch) =>
        named("Toggle Scratch Terminal"), short("Hide"), letter('s');
    /// Turn the scratch terminal into a tab.
    PromoteScratch: "Promote Scratch to Tab", Action::PromoteScratch,
        |f| (f.has_workspace && f.has_scratch).then_some(Command::PromoteScratch) =>
        short("Promote to Tab"), letter('p');
    /// Review a current-tab broadcast or stop one in progress.
    BroadcastInput: "Broadcast Input…", Action::BroadcastInput,
        |f| promotable_pane(f).map(|_| Command::BroadcastInput) => letter('b');
    /// Pick a peer in this tab.
    StackWith: "Stack with…", Action::StackWith,
        |f| promotable_pane(f).map(Command::StackWith) => letter('t');
    /// Raise a pane over the tiled area.
    FloatPane: "Float", Action::FloatPane,
        |f| arrange(f,witty_protocol::PaneAction::Float) => letter('o');
    /// Keep a floating pane above the other floats.
    PinPane: "Pin", Action::PinPane,
        |f| arrange(f,witty_protocol::PaneAction::Pin) => letter('i');
    /// Restore the original split position.
    DockPane: "Dock", Action::DockPane,
        |f| arrange(f,witty_protocol::PaneAction::Dock) => letter('k');
    /// Temporarily show the keyboard's split pane alone.
    ZoomPane: "Zoom Pane", Action::ZoomPane,
        |f| promotable_pane(f).map(Command::ZoomPane) =>
        letter('z');
    /// Exchange the selected pane with its neighbor.
    SwapLeft: "Swap Left", Action::SwapLeft,
        |f| swap(f,FocusDir::Left) => letter('l');
    /// Exchange the selected pane with its neighbor.
    SwapRight: "Swap Right", Action::SwapRight,
        |f| swap(f,FocusDir::Right) => letter('r');
    /// Exchange the selected pane with its neighbor.
    SwapUp: "Swap Up", Action::SwapUp,
        |f| swap(f,FocusDir::Up) => letter('u');
    /// Exchange the selected pane with its neighbor.
    SwapDown: "Swap Down", Action::SwapDown,
        |f| swap(f,FocusDir::Down) => letter('d');
    /// Turn the keyboard's pane into a tab: not the scratch terminal, not a
    /// pane alone in its tab.
    PromotePane: "Promote Pane to Tab", Action::PromotePane,
        |f| promotable_pane(f).map(Command::PromotePane) =>
        letter('p');
    /// Move the active tab to a new window.
    MoveTabToNewWindow: "Move Tab to New Window", Action::MoveTabToNewWindow,
        |f| tab_to_new_window(f).map(Command::MoveTabToNewWindow) =>
        short("Move to New Window"), offered(opens), refused(only_tab_refusal), letter('m');
    /// Close this window.
    CloseWindow: "Close Window", Action::CloseWindow, |_| Some(Command::CloseWindow) =>
        letter('c');
    /// End every terminal and stop the server.
    QuitAll: "Quit and End Everything", Action::QuitAll, |_| Some(Command::QuitAll) =>
        letter('q');
    /// Resize panes with the arrow keys.
    ResizeMode: "Resize Panes", Action::ResizeMode, |f| focus(f).map(|_| Command::ResizeMode) =>
        letter('r');
    /// Move the focused pane's edge left.
    ResizeLeft: "Resize Pane Left", Action::ResizeLeft,
        |f| focus(f).map(|_| Command::Resize(FocusDir::Left));
    /// Move the focused pane's edge right.
    ResizeRight: "Resize Pane Right", Action::ResizeRight,
        |f| focus(f).map(|_| Command::Resize(FocusDir::Right));
    /// Move the focused pane's edge up.
    ResizeUp: "Resize Pane Up", Action::ResizeUp,
        |f| focus(f).map(|_| Command::Resize(FocusDir::Up));
    /// Move the focused pane's edge down.
    ResizeDown: "Resize Pane Down", Action::ResizeDown,
        |f| focus(f).map(|_| Command::Resize(FocusDir::Down));
    /// Drive the menu bar from the keyboard.
    MenuMode: "Menu Mode", Action::MenuMode, |_| Some(Command::ToggleMenuMode);
    /// Turn Witty mode on or off.
    ToggleWittyMode: "Witty Mode", Action::ToggleWittyMode,
        |_| Some(Command::ToggleWittyMode) =>
        named("Toggle Witty Mode"), letter('w');
    /// Close the active tab.
    CloseTab: "Close Tab", Action::CloseTab, |f| tab(f).map(Command::CloseTab) =>
        short("Close"), letter('c');
    /// Close every tab but the active one.
    CloseOtherTabs: "Close Other Tabs", Action::CloseOtherTabs,
        |f| tab(f).filter(|_| !only_tab(f.tabs)).map(Command::CloseOtherTabs) =>
        short("Close Others"), letter('o');
    /// Rename the active tab.
    RenameTab: "Rename Tab…", Action::RenameTab, |f| tab(f).map(Command::RenameTab) =>
        short("Rename"), letter('r');
    /// Reopen the most recently closed session.
    ReopenClosed: "Reopen Last Closed", Action::ReopenClosed,
        |f| f.closed.first().map(|s| Command::ReopenClosed(s.id)) =>
        letter('e');
    /// Go to tab 1.
    GoToTab1: "Go to Tab 1", Action::GoToTab1, |f| go_to(f, 0);
    /// Go to tab 2.
    GoToTab2: "Go to Tab 2", Action::GoToTab2, |f| go_to(f, 1);
    /// Go to tab 3.
    GoToTab3: "Go to Tab 3", Action::GoToTab3, |f| go_to(f, 2);
    /// Go to tab 4.
    GoToTab4: "Go to Tab 4", Action::GoToTab4, |f| go_to(f, 3);
    /// Go to tab 5.
    GoToTab5: "Go to Tab 5", Action::GoToTab5, |f| go_to(f, 4);
    /// Go to tab 6.
    GoToTab6: "Go to Tab 6", Action::GoToTab6, |f| go_to(f, 5);
    /// Go to tab 7.
    GoToTab7: "Go to Tab 7", Action::GoToTab7, |f| go_to(f, 6);
    /// Go to tab 8.
    GoToTab8: "Go to Tab 8", Action::GoToTab8, |f| go_to(f, 7);
    /// Go to the last tab.
    GoToLastTab: "Go to Last Tab", Action::GoToLastTab,
        |f| go_to(f, f.tabs.len().checked_sub(1)?);
    /// Move the active tab one place left.
    MoveTabLeft: "Move Tab Left", Action::MoveTabLeft,
        tab_left =>
        letter('h');
    /// Move the active tab one place right.
    MoveTabRight: "Move Tab Right", Action::MoveTabRight,
        tab_right =>
        letter('l');
    /// Tabs that do not fit wrap onto more rows.
    TabStyleWrap: "Wrap", Action::TabStyleWrap,
        |_| Some(Command::SetTabStyle(TabStyle::Wrap)) =>
        named("Tab Style: Wrap"), letter('w');
    /// Tabs that do not fit scroll.
    TabStyleScroll: "Scroll", Action::TabStyleScroll,
        |_| Some(Command::SetTabStyle(TabStyle::Scroll)) =>
        named("Tab Style: Scroll"), letter('s');
    /// The tab bar at the top of the window.
    TabPositionTop: "Top", Action::TabPositionTop,
        |_| Some(Command::SetTabPosition(TabPosition::Top)) =>
        named("Tab Position: Top"), letter('t');
    /// The tab bar at the bottom of the window.
    TabPositionBottom: "Bottom", Action::TabPositionBottom,
        |_| Some(Command::SetTabPosition(TabPosition::Bottom)) =>
        named("Tab Position: Bottom"), letter('b');
    /// Start a new workspace (asks for its name).
    NewWorkspace: "New Workspace…", Action::NewWorkspace, |_| Some(Command::NewWorkspace) =>
        named("New Workspace…"), letter('n');
    /// Manage workspace folders across windows.
    WorkspaceManager: "Workspace Manager…", Action::WorkspaceManager,
        |_| Some(Command::WorkspaceManager) => letter('a');
    /// Show the messages between agents, a page of the Overview.
    AgentMessages: "Agent Messages", Action::AgentMessages, |_| Some(Command::AgentMessages);
    /// Save terminal tabs and profile references.
    SaveLayout: "Save Layout…", Action::SaveLayout,
        |f| in_workspace(f,Command::SaveLayout) => letter('l');
    /// Start a fresh workspace from a reviewed layout.
    OpenLayout: "Open Layout…", Action::OpenLayout,
        |f| in_workspace(f,Command::OpenLayout) => letter('u');
    /// Rename this window's workspace.
    RenameWorkspace: "Rename Workspace…", Action::RenameWorkspace,
        |f| in_workspace(f, Command::RenameWorkspace) =>
        letter('r');
    /// End this window's workspace.
    EndWorkspace: "End Workspace…", Action::EndWorkspace,
        |f| f.workspace.filter(|_| f.has_workspace).map(Command::EndWorkspace) =>
        letter('e');
    /// Show or hide the focused pane's activity panel.
    ToggleActivityPanel: "Activity panel", Action::ToggleActivityPanel,
        |f| focus(f).map(Command::ToggleActivityPanel) =>
        named("Toggle Activity Panel"), letter('a');
    /// Open or close the Overview.
    OpenOverview: "Open Overview", Action::OpenOverview, |_| Some(Command::OpenOverview) =>
        letter('o');
    /// Search the keyboard's terminal.
    Find: "Find…", Action::Find, |f| keys(f).map(Command::Find) =>
        letter('f');
    /// Select and copy text in the keyboard's terminal with the keyboard.
    SelectMode: "Select Mode", Action::SelectMode, |f| keys(f).map(Command::SelectMode) =>
        letter('m');
    /// Label visible links and tokens to copy or open.
    QuickSelect: "Quick Select", Action::QuickSelect, |f| keys(f).map(Command::QuickSelect) =>
        letter('q');
    /// Move to the previous shell prompt.
    PreviousPrompt: "Previous Prompt", Action::PreviousPrompt, |f| keys(f).map(Command::PreviousPrompt) =>
        letter('v');
    /// Move to the next shell prompt.
    NextPrompt: "Next Prompt", Action::NextPrompt, |f| keys(f).map(Command::NextPrompt) =>
        letter('n');
    /// Move to the previous command that failed.
    PreviousFailedCommand: "Previous Failed Command", Action::PreviousFailedCommand, |f| keys(f).map(Command::PreviousFailedCommand) =>
        letter('e');
    /// Scroll the current command to the top.
    ScrollCommandToTop: "Scroll Command to Top", Action::ScrollCommandToTop, |f| keys(f).map(Command::ScrollCommandToTop) =>
        letter('t');
    /// Select the current command’s output.
    SelectCommandOutput: "Select Command Output", Action::SelectCommandOutput, |f| keys(f).map(Command::SelectCommandOutput) =>
        letter('u');
    /// Copy the last command’s output.
    CopyLastOutput: "Copy Last Output", Action::CopyLastOutput, |f| keys(f).map(Command::CopyLastOutput) =>
        letter('l');
    /// Show the list of keyboard shortcuts.
    ShowShortcuts: "Keyboard Shortcuts", Action::ShowShortcuts,
        |_| Some(Command::ShowShortcuts) =>
        letter('k');
    /// Open the user guides in the browser.
    OpenUserGuides: "User Guides", Action::OpenUserGuides, |_| Some(Command::OpenUserGuides) =>
        letter('u');
    /// Show what the tab markers mean.
    ShowTabMarkers: "Tab markers", Action::ShowTabMarkers, |_| Some(Command::ShowTabMarkers) =>
        letter('m');
    /// Show the About dialog.
    ShowAbout: "About Witty", Action::ShowAbout, |_| Some(Command::ShowAbout) =>
        letter('a');
}
