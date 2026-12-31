//! What kind of command a [`Command`] is, for the places that handle one
//! group of commands and ignore the rest. The one exhaustive match over
//! `Command` that they share: a new variant must be placed here, so it
//! never falls through a wildcard arm.

use witty_protocol::{SplitDir, TabId, TerminalId, WorkspaceId};

use super::{Command, WorkspaceChoice};

/// A command that starts a terminal or a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchCommand {
    /// New Tab with the default profile.
    NewTab,
    /// New Tab with the profile at this index.
    NewTabWith(usize),
    /// New Window.
    NewWindow,
    /// Split a terminal.
    Split(TerminalId, SplitDir),
    /// Split a terminal with the profile at this index.
    SplitWith(TerminalId, SplitDir, usize),
}

/// A command about workspaces: starting, renaming, ending, opening them, or
/// moving a tab or pane to one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceCommand {
    /// New Workspace.
    New,
    /// Rename this window's workspace.
    Rename,
    /// End a workspace.
    End(WorkspaceId),
    /// Open a workspace.
    Open(WorkspaceId),
    /// Transfer a workspace here or to a new window.
    Move(WorkspaceId, bool),
    /// Move a tab to a workspace.
    MoveTab(TabId, WorkspaceChoice),
    /// Move a pane to a workspace.
    MovePane(TerminalId, WorkspaceChoice),
}

/// The group a [`Command`] belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandKind {
    /// Starts a terminal or a window.
    Launch(LaunchCommand),
    /// Acts on workspaces.
    Workspace(WorkspaceCommand),
    /// Neither.
    Other,
}

impl Command {
    /// The group this command belongs to.
    #[must_use]
    pub fn kind(self) -> CommandKind {
        use CommandKind::{Launch, Other, Workspace};
        match self {
            Self::NewTab => Launch(LaunchCommand::NewTab),
            Self::NewTabWith(i) => Launch(LaunchCommand::NewTabWith(i)),
            Self::NewWindow => Launch(LaunchCommand::NewWindow),
            Self::Split(term, dir) => Launch(LaunchCommand::Split(term, dir)),
            Self::SplitWith(term, dir, i) => Launch(LaunchCommand::SplitWith(term, dir, i)),
            Self::MoveWorkspace(id, new) => Workspace(WorkspaceCommand::Move(id, new)),
            Self::NewWorkspace => Workspace(WorkspaceCommand::New),
            Self::RenameWorkspace => Workspace(WorkspaceCommand::Rename),
            Self::EndWorkspace(id) => Workspace(WorkspaceCommand::End(id)),
            Self::OpenWorkspace(id) => Workspace(WorkspaceCommand::Open(id)),
            Self::MoveTabToWorkspace(tab, choice) => {
                Workspace(WorkspaceCommand::MoveTab(tab, choice))
            }
            Self::MovePaneToWorkspace(term, choice) => {
                Workspace(WorkspaceCommand::MovePane(term, choice))
            }
            Self::OpenGit(_)
            | Self::FileBrowser(_)
            | Self::CloseTerminal(_)
            | Self::WorkspaceManager
            | Self::AgentMessages
            | Self::OpenOverview
            | Self::CloseWindow
            | Self::QuitAll
            | Self::Copy
            | Self::Paste(_)
            | Self::PasteRaw(_)
            | Self::SelectAll(_)
            | Self::Find(_)
            | Self::SelectMode(_)
            | Self::QuickSelect(_)
            | Self::PreviousPrompt(_)
            | Self::PreviousFailedCommand(_)
            | Self::NextPrompt(_)
            | Self::ScrollCommandToTop(_)
            | Self::SelectCommandOutput(_)
            | Self::CopyLastOutput(_)
            | Self::FontBigger
            | Self::FontSmaller
            | Self::FontReset
            | Self::SaveFontSize
            | Self::SetTabStyle(_)
            | Self::SetTabPosition(_)
            | Self::ReopenClosed(_)
            | Self::SelectTab(_)
            | Self::MoveTab { .. }
            | Self::CloseTab(_)
            | Self::CloseOtherTabs(_)
            | Self::RenameTab(_)
            | Self::OpenPalette
            | Self::OpenSettings
            | Self::ToggleScratch
            | Self::PromoteScratch
            | Self::SaveLayout
            | Self::OpenLayout
            | Self::BroadcastInput
            | Self::StackWith(_)
            | Self::ArrangePane(..)
            | Self::ZoomPane(_)
            | Self::PromotePane(_)
            | Self::MoveTabToNewWindow(_)
            | Self::ResizeMode
            | Self::Resize(_)
            | Self::ShowShortcuts
            | Self::OpenUserGuides
            | Self::ShowTabMarkers
            | Self::ShowAbout
            | Self::ToggleActivityPanel(_)
            | Self::SwapPanes(..)
            | Self::FocusPane(_)
            | Self::CycleTab { .. }
            | Self::ScrollPage { .. }
            | Self::ToggleMenuMode
            | Self::ToggleWittyMode => Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_protocol::SessionId;

    fn tab(n: u64) -> TabId {
        TabId::from(n)
    }

    fn t(n: u64) -> TerminalId {
        TerminalId::from(n)
    }

    #[test]
    fn every_command_is_placed_in_its_group() {
        use CommandKind::{Launch, Other, Workspace};
        let w = WorkspaceId::from(3);
        let table = [
            (Command::NewTab, Launch(LaunchCommand::NewTab)),
            (Command::NewTabWith(2), Launch(LaunchCommand::NewTabWith(2))),
            (Command::NewWindow, Launch(LaunchCommand::NewWindow)),
            (
                Command::Split(t(1), SplitDir::Down),
                Launch(LaunchCommand::Split(t(1), SplitDir::Down)),
            ),
            (
                Command::SplitWith(t(1), SplitDir::Right, 4),
                Launch(LaunchCommand::SplitWith(t(1), SplitDir::Right, 4)),
            ),
            (Command::NewWorkspace, Workspace(WorkspaceCommand::New)),
            (
                Command::RenameWorkspace,
                Workspace(WorkspaceCommand::Rename),
            ),
            (
                Command::EndWorkspace(w),
                Workspace(WorkspaceCommand::End(w)),
            ),
            (
                Command::OpenWorkspace(w),
                Workspace(WorkspaceCommand::Open(w)),
            ),
            (
                Command::MoveTabToWorkspace(tab(1), WorkspaceChoice::New),
                Workspace(WorkspaceCommand::MoveTab(tab(1), WorkspaceChoice::New)),
            ),
            (
                Command::MovePaneToWorkspace(t(2), WorkspaceChoice::Existing(w)),
                Workspace(WorkspaceCommand::MovePane(
                    t(2),
                    WorkspaceChoice::Existing(w),
                )),
            ),
            // A sample of the rest, near misses first.
            (Command::OpenGit(Some(t(1))), Other),
            (Command::FileBrowser(Some(t(1))), Other),
            (Command::CloseTerminal(t(1)), Other),
            (Command::WorkspaceManager, Other),
            (Command::AgentMessages, Other),
            (Command::OpenOverview, Other),
            (Command::CloseWindow, Other),
            (Command::ReopenClosed(SessionId::from(1)), Other),
            (Command::SelectTab(tab(0)), Other),
            (Command::MoveTabToNewWindow(tab(0)), Other),
            (Command::ToggleScratch, Other),
            (Command::PromoteScratch, Other),
            (Command::FocusPane(t(1)), Other),
            (Command::CycleTab { forward: true }, Other),
            (Command::ToggleMenuMode, Other),
            (Command::ToggleWittyMode, Other),
        ];
        for (cmd, kind) in table {
            assert_eq!(cmd.kind(), kind, "{cmd:?}");
        }
    }
}
