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

use jetty_config::{Action, TabPosition, TabStyle};
use jetty_core::FocusDir;
use jetty_protocol::SplitDir;

use super::rules::{
    focus, go_to, in_workspace, keys, only_tab_refusal, opens, promotable_pane, tab, tab_left,
    tab_right, tab_to_new_window,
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
    /// The action whose chord runs it, if it can have one.
    pub action: Option<Action>,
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
    const fn new(
        id: CommandId,
        label: &'static str,
        action: Option<Action>,
        resolve: Resolve,
    ) -> Self {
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
            .find(|id| id.spec().action == Some(action))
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
            /// Every built-in command: those with an action in
            /// [`Action::ALL`]'s order (the palette's and Help's), then the
            /// rest.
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
    NewTab: "New Tab", Some(Action::NewTab), |_| Some(Command::NewTab);
    /// Open a window on a new workspace (single window mode: start one here).
    NewWindow: "New Window", Some(Action::NewWindow), |_| Some(Command::NewWindow) =>
        offered(opens);
    /// Close the keyboard's terminal.
    ClosePane: "Close Pane", Some(Action::ClosePane), |f| keys(f).map(Command::CloseTerminal) =>
        short("Close");
    /// Split the focused pane side by side.
    SplitRight: "Split Right", Some(Action::SplitRight),
        |f| focus(f).map(|t| Command::Split(t, SplitDir::Right));
    /// Split the focused pane top and bottom.
    SplitDown: "Split Down", Some(Action::SplitDown),
        |f| focus(f).map(|t| Command::Split(t, SplitDir::Down));
    /// Focus the pane to the left.
    FocusLeft: "Focus Left", Some(Action::FocusLeft),
        |f| focus(f).map(|_| Command::FocusPane(FocusDir::Left));
    /// Focus the pane to the right.
    FocusRight: "Focus Right", Some(Action::FocusRight),
        |f| focus(f).map(|_| Command::FocusPane(FocusDir::Right));
    /// Focus the pane above.
    FocusUp: "Focus Up", Some(Action::FocusUp),
        |f| focus(f).map(|_| Command::FocusPane(FocusDir::Up));
    /// Focus the pane below.
    FocusDown: "Focus Down", Some(Action::FocusDown),
        |f| focus(f).map(|_| Command::FocusPane(FocusDir::Down));
    /// Go to the next tab.
    NextTab: "Next Tab", Some(Action::NextTab),
        |f| (f.has_workspace && f.tabs.len() > 1).then_some(Command::CycleTab { forward: true });
    /// Go to the previous tab.
    PrevTab: "Previous Tab", Some(Action::PrevTab),
        |f| (f.has_workspace && f.tabs.len() > 1).then_some(Command::CycleTab { forward: false });
    /// Copy the selection.
    Copy: "Copy", Some(Action::Copy),
        |f| (f.has_workspace && f.has_selection).then_some(Command::Copy);
    /// Paste into the keyboard's terminal.
    Paste: "Paste", Some(Action::Paste), |f| keys(f).map(Command::Paste);
    /// Scroll the keyboard's terminal a page up.
    ScrollPageUp: "Scroll Page Up", Some(Action::ScrollPageUp),
        |f| keys(f).map(|term| Command::ScrollPage { term, up: true });
    /// Scroll the keyboard's terminal a page down.
    ScrollPageDown: "Scroll Page Down", Some(Action::ScrollPageDown),
        |f| keys(f).map(|term| Command::ScrollPage { term, up: false });
    /// Font size up.
    FontBigger: "Font Bigger", Some(Action::FontBigger), |_| Some(Command::FontBigger);
    /// Font size down.
    FontSmaller: "Font Smaller", Some(Action::FontSmaller), |_| Some(Command::FontSmaller);
    /// Font size back to the configured one.
    FontReset: "Font Reset", Some(Action::FontReset), |_| Some(Command::FontReset);
    /// Write this window's font size to the config file as the default.
    SaveFontSize: "Save Font Size as Default", Some(Action::SaveFontSize),
        |_| Some(Command::SaveFontSize) =>
        letter('d');
    /// Select all of the keyboard's terminal.
    SelectAll: "Select All", Some(Action::SelectAll), |f| keys(f).map(Command::SelectAll);
    /// Open the command palette.
    CommandPalette: "Command Palette…", Some(Action::CommandPalette),
        |_| Some(Command::OpenPalette);
    /// Open the settings.
    OpenSettings: "Settings…", Some(Action::OpenSettings), |_| Some(Command::OpenSettings) =>
        named("Open Settings");
    /// Show or hide the scratch terminal.
    ToggleScratch: "Scratch Terminal", Some(Action::ToggleScratch),
        |f| in_workspace(f, Command::ToggleScratch) =>
        named("Toggle Scratch Terminal"), short("Hide"), letter('s');
    /// Turn the scratch terminal into a tab.
    PromoteScratch: "Promote Scratch to Tab", Some(Action::PromoteScratch),
        |f| (f.has_workspace && f.has_scratch).then_some(Command::PromoteScratch) =>
        short("Promote to Tab"), letter('p');
    /// Turn the keyboard's pane into a tab: not the scratch terminal, not a
    /// pane alone in its tab.
    PromotePane: "Promote Pane to Tab", Some(Action::PromotePane),
        |f| promotable_pane(f).map(Command::PromotePane);
    /// Move the active tab to a new window.
    MoveTabToNewWindow: "Move Tab to New Window", Some(Action::MoveTabToNewWindow),
        |f| tab_to_new_window(f).map(Command::MoveTabToNewWindow) =>
        short("Move to New Window"), offered(opens), refused(only_tab_refusal);
    /// Close this window.
    CloseWindow: "Close Window", Some(Action::CloseWindow), |_| Some(Command::CloseWindow);
    /// End every terminal and stop the server.
    QuitAll: "Quit and End Everything", Some(Action::QuitAll), |_| Some(Command::QuitAll);
    /// Resize panes with the arrow keys.
    ResizeMode: "Resize Panes", Some(Action::ResizeMode), |f| focus(f).map(|_| Command::ResizeMode);
    /// Move the focused pane's edge left.
    ResizeLeft: "Resize Pane Left", Some(Action::ResizeLeft),
        |f| focus(f).map(|_| Command::Resize(FocusDir::Left));
    /// Move the focused pane's edge right.
    ResizeRight: "Resize Pane Right", Some(Action::ResizeRight),
        |f| focus(f).map(|_| Command::Resize(FocusDir::Right));
    /// Move the focused pane's edge up.
    ResizeUp: "Resize Pane Up", Some(Action::ResizeUp),
        |f| focus(f).map(|_| Command::Resize(FocusDir::Up));
    /// Move the focused pane's edge down.
    ResizeDown: "Resize Pane Down", Some(Action::ResizeDown),
        |f| focus(f).map(|_| Command::Resize(FocusDir::Down));
    /// Drive the menu bar from the keyboard.
    MenuMode: "Menu Mode", Some(Action::MenuMode), |_| Some(Command::ToggleMenuMode);
    /// Close the active tab.
    CloseTab: "Close Tab", Some(Action::CloseTab), |f| tab(f).map(Command::CloseTab) =>
        short("Close");
    /// Close every tab but the active one.
    CloseOtherTabs: "Close Other Tabs", Some(Action::CloseOtherTabs),
        |f| tab(f).filter(|_| !only_tab(f.tabs)).map(Command::CloseOtherTabs) =>
        short("Close Others");
    /// Rename the active tab.
    RenameTab: "Rename Tab…", Some(Action::RenameTab), |f| tab(f).map(Command::RenameTab) =>
        short("Rename");
    /// Reopen the most recently closed session.
    ReopenClosed: "Reopen Last Closed", Some(Action::ReopenClosed),
        |f| f.closed.first().map(|s| Command::ReopenClosed(s.id));
    /// Go to tab 1.
    GoToTab1: "Go to Tab 1", Some(Action::GoToTab1), |f| go_to(f, 0);
    /// Go to tab 2.
    GoToTab2: "Go to Tab 2", Some(Action::GoToTab2), |f| go_to(f, 1);
    /// Go to tab 3.
    GoToTab3: "Go to Tab 3", Some(Action::GoToTab3), |f| go_to(f, 2);
    /// Go to tab 4.
    GoToTab4: "Go to Tab 4", Some(Action::GoToTab4), |f| go_to(f, 3);
    /// Go to tab 5.
    GoToTab5: "Go to Tab 5", Some(Action::GoToTab5), |f| go_to(f, 4);
    /// Go to tab 6.
    GoToTab6: "Go to Tab 6", Some(Action::GoToTab6), |f| go_to(f, 5);
    /// Go to tab 7.
    GoToTab7: "Go to Tab 7", Some(Action::GoToTab7), |f| go_to(f, 6);
    /// Go to tab 8.
    GoToTab8: "Go to Tab 8", Some(Action::GoToTab8), |f| go_to(f, 7);
    /// Go to the last tab.
    GoToLastTab: "Go to Last Tab", Some(Action::GoToLastTab),
        |f| go_to(f, f.tabs.len().checked_sub(1)?);
    /// Move the active tab one place left.
    MoveTabLeft: "Move Tab Left", Some(Action::MoveTabLeft),
        tab_left =>
        letter('h');
    /// Move the active tab one place right.
    MoveTabRight: "Move Tab Right", Some(Action::MoveTabRight),
        tab_right =>
        letter('l');
    /// Tabs that do not fit wrap onto more rows.
    TabStyleWrap: "Wrap", Some(Action::TabStyleWrap),
        |_| Some(Command::SetTabStyle(TabStyle::Wrap)) =>
        named("Tab Style: Wrap");
    /// Tabs that do not fit scroll.
    TabStyleScroll: "Scroll", Some(Action::TabStyleScroll),
        |_| Some(Command::SetTabStyle(TabStyle::Scroll)) =>
        named("Tab Style: Scroll");
    /// The tab bar at the top of the window.
    TabPositionTop: "Top", Some(Action::TabPositionTop),
        |_| Some(Command::SetTabPosition(TabPosition::Top)) =>
        named("Tab Position: Top");
    /// The tab bar at the bottom of the window.
    TabPositionBottom: "Bottom", Some(Action::TabPositionBottom),
        |_| Some(Command::SetTabPosition(TabPosition::Bottom)) =>
        named("Tab Position: Bottom");
    /// Start a new workspace (asks for its name).
    NewWorkspace: "New Workspace…", Some(Action::NewWorkspace), |_| Some(Command::NewWorkspace) =>
        named("New Workspace…");
    /// Rename this window's workspace.
    RenameWorkspace: "Rename Workspace…", Some(Action::RenameWorkspace),
        |f| in_workspace(f, Command::RenameWorkspace);
    /// End this window's workspace.
    EndWorkspace: "End Workspace…", Some(Action::EndWorkspace),
        |f| f.workspace.filter(|_| f.has_workspace).map(Command::EndWorkspace);
    /// Show or hide the focused pane's activity panel.
    ToggleActivityPanel: "Activity panel", Some(Action::ToggleActivityPanel),
        |f| focus(f).map(Command::ToggleActivityPanel) =>
        named("Toggle Activity Panel"), letter('a');
    /// Open or close the Overview.
    OpenOverview: "Open Overview", Some(Action::OpenOverview), |_| Some(Command::OpenOverview);
    /// Search the keyboard's terminal.
    Find: "Find…", Some(Action::Find), |f| keys(f).map(Command::Find);
    /// Select and copy text in the keyboard's terminal with the keyboard.
    SelectMode: "Select Mode", Some(Action::SelectMode), |f| keys(f).map(Command::SelectMode);
    /// Show the list of keyboard shortcuts.
    ShowShortcuts: "Keyboard Shortcuts", Some(Action::ShowShortcuts),
        |_| Some(Command::ShowShortcuts);
    /// Open the user guides in the browser.
    OpenUserGuides: "User Guides", Some(Action::OpenUserGuides), |_| Some(Command::OpenUserGuides);
    /// Show the About dialog.
    ShowAbout: "About Jetty", Some(Action::ShowAbout), |_| Some(Command::ShowAbout);
}
