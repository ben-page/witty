//! The window's side of workspaces: the server's workspace list and the
//! switcher entries made from it, the preferences the server needs (sent once
//! the connection is ready and again whenever the settings change them),
//! carrying out workspace commands (new, rename, open, moving tabs and panes
//! between workspaces; the Rename Workspace dialog is in `dialogs`).

use witty_protocol::{
    ClientMsg, ClientPrefs, TabId, TerminalId, WireName, WorkspaceId, WorkspaceSummary,
    WorkspaceTarget, WorkspaceView,
};

use witty_config::{NewTerminal, Settings};

use crate::WindowTarget;

use super::{ClientApp, Confirmed, Dialog};
use crate::command::{
    Command, CommandKind, LaunchCommand, ONLY_ONE_TAB, SwitcherEntry, WorkspaceChoice,
    WorkspaceCommand, only_tab, only_terminal, tab_index,
};
use crate::conn::ConnState;
use crate::workspaces::{
    WorkspaceOutcome, new_workspace, open_workspace, prefs_of, switcher_entries,
};

/// The window a New Tab command opens under `new_terminal = "window"`: the
/// profile it names (New Tab: the default) in the keyboard's terminal's
/// folder, `keys` (as New Tab). `None` if
/// the setting is `Tab`, the command is no New Tab, or the profile index is
/// out of range.
fn new_terminal_target(
    settings: &Settings,
    cmd: &Command,
    keys: Option<TerminalId>,
) -> Option<WindowTarget> {
    if settings.new_terminal != NewTerminal::Window {
        return None;
    }
    let index = match cmd.kind() {
        CommandKind::Launch(LaunchCommand::NewTab) => settings.default_profile_index(),
        CommandKind::Launch(LaunchCommand::NewTabWith(i)) => i,
        CommandKind::Launch(
            LaunchCommand::NewWindow | LaunchCommand::Split(..) | LaunchCommand::SplitWith(..),
        )
        | CommandKind::Workspace(_)
        | CommandKind::Other => return None,
    };
    let profile = settings.profiles.get(index)?;
    Some(WindowTarget::NewWorkspace {
        cwd_from: keys,
        profile: Some(profile.name.clone()),
        name: None,
    })
}

/// The window's workspace state.
#[derive(Default)]
pub(super) struct WorkspacesUi {
    /// Every workspace, as the server last listed them.
    pub(super) list: Vec<WorkspaceSummary>,
    /// `list` as the switcher, menus and palette show it; recomputed when
    /// the list or this window's workspace changes.
    pub(super) switcher: Vec<SwitcherEntry>,
    /// Stable for one connection, including when a new list and the view arrive separately.
    owner: Option<witty_protocol::WindowId>,
    /// Whether another workspace is parked in this window.
    has_siblings: bool,
    /// The preferences last sent to the server (`None`: not sent on this
    /// connection yet).
    sent_prefs: Option<ClientPrefs>,
}

impl WorkspacesUi {
    /// Single window mode also owns detached workspaces waiting to be opened.
    pub(super) fn has_multiple(&self, mode: witty_config::WindowMode) -> bool {
        if mode == witty_config::WindowMode::Single {
            self.list.len() > 1
        } else {
            mode.switches() && self.has_siblings
        }
    }

    /// Forgets the old connection's list and preferences (a reconnect gets
    /// the list again and sends the preferences again).
    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}

impl ClientApp {
    /// Whether the workspace view held has `tab`: a tab command naming a
    /// tab that is gone does nothing.
    pub(super) fn has_tab(&self, tab: TabId) -> bool {
        self.mirror
            .workspace()
            .is_some_and(|ws| tab_index(&ws.tabs, tab).is_some())
    }

    /// Moves `tab` into a new window, or says why it cannot be.
    pub(super) fn move_tab_to_new_window(&mut self, tab: TabId) {
        match self.mirror.workspace().map(|ws| move_tab_outcome(ws, tab)) {
            Some(MoveTabOutcome::Move(tab)) => {
                self.move_reviewed(ClientMsg::MoveTabToNewWindow { tab });
            }
            Some(MoveTabOutcome::OnlyTab) => self.show_notice(ONLY_ONE_TAB),
            Some(MoveTabOutcome::Nothing) | None => {}
        }
    }

    /// Sends the window's preferences once the connection is ready, and again
    /// whenever they differ from what was sent (a settings reload; a
    /// reconnect clears what was sent, so it sends them again).
    pub(super) fn sync_prefs(&mut self) {
        if self.conn_state() != Some(ConnState::Ready) {
            return;
        }
        let prefs = prefs_of(self.settings.get());
        if self.workspaces.sent_prefs.as_ref() != Some(&prefs) {
            self.send(ClientMsg::SetPrefs(prefs.clone()));
            self.workspaces.sent_prefs = Some(prefs);
        }
    }

    /// Takes the server's workspace list.
    pub(super) fn set_workspaces(&mut self, list: Vec<WorkspaceSummary>) {
        if let Some(Dialog::WorkspaceManager(manager)) = self.dialog.as_mut() {
            manager.refresh(&list, self.profiles.home.as_deref());
        }
        self.workspaces.list = list;
        self.toasts.workspaces_listed(&self.workspaces.list);
        if let Some(ov) = &mut self.overview {
            ov.set_homes(&self.workspaces.list);
        }
        self.refresh_switcher();
    }

    /// The server's workspace list.
    pub(super) fn workspace_list(&self) -> &[WorkspaceSummary] {
        &self.workspaces.list
    }

    /// Recomputes the switcher entries from the list and this window's
    /// workspace (when either changes, never per frame).
    pub(super) fn refresh_switcher(&mut self) {
        let current = self.mirror.workspace().map(|w| w.id);
        let list = &self.workspaces.list;
        let owner = list
            .iter()
            .find(|e| Some(e.id) == current)
            .and_then(|e| e.owner);
        if let Some(owner) = owner
            && list.iter().any(|ws| ws.shown && Some(ws.id) == current)
            && *self.workspaces.owner.get_or_insert(owner) == owner
        {
            self.git.retain_owned(list, owner);
        }
        self.workspaces.has_siblings = owner.is_some()
            && list
                .iter()
                .any(|e| Some(e.id) != current && !e.shown && e.owner == owner);
        self.workspaces.switcher = switcher_entries(&self.workspaces.list, current);
    }

    /// New Tab or New Tab with Profile under `new_terminal = "window"`: opens
    /// a window and returns `true`. Returns `false` under `"tab"`, and in
    /// single window mode, which treats `"window"` as `"tab"` (ADR-0031),
    /// leaving the command to the tab path.
    pub(super) fn new_terminal(&mut self, cmd: &Command) -> bool {
        if self.settings.get().new_terminal != NewTerminal::Window || self.single_window() {
            return false;
        }
        if let Some(target) = new_terminal_target(self.settings.get(), cmd, self.key_target()) {
            self.queue_launch(target);
        } else {
            tracing::debug!(?cmd, "new terminal: no such profile");
        }
        true
    }

    /// Asks before ending this window's workspace (`id` must be it).
    fn ask_end_workspace(&mut self, id: WorkspaceId) {
        let Some(ws) = self.mirror.workspace().filter(|w| w.id == id) else {
            return;
        };
        let d = Dialog::Confirm {
            text: crate::end_workspace::window_question(ws, |t| self.is_busy(t)),
            ok: crate::end_workspace::OK,
            then: Confirmed::Send(vec![ClientMsg::EndWorkspace { workspace: id }]),
        };
        self.open_dialog(d);
    }

    /// Carries out a workspace command; other commands do nothing here.
    pub(super) fn run_workspace_command(&mut self, cmd: Command) {
        let mode = self.settings.get().workspaces.window_mode;
        let CommandKind::Workspace(cmd) = cmd.kind() else {
            return;
        };
        match cmd {
            // Asks for a name first: the dialog's Create runs
            // `start_new_workspace`.
            WorkspaceCommand::New => {
                self.open_dialog(Dialog::NewWorkspace {
                    folder: Box::default(),
                    text: String::new(),
                });
            }
            WorkspaceCommand::Rename => {
                if let Some(ws) = self.mirror.workspace() {
                    let d = Dialog::RenameWorkspace {
                        workspace: ws.id,
                        current: ws.name.to_string(),
                        text: ws.name.to_string(),
                    };
                    self.open_dialog(d);
                }
            }
            WorkspaceCommand::End(id) => self.ask_end_workspace(id),
            WorkspaceCommand::Move(workspace, new_window) => {
                if mode == witty_config::WindowMode::Switcher {
                    self.move_reviewed(ClientMsg::MoveWorkspace {
                        workspace,
                        new_window,
                    });
                }
            }
            WorkspaceCommand::Open(id) => {
                let outcome = open_workspace(mode, id, &self.workspaces.switcher);
                self.carry_out(outcome);
            }
            WorkspaceCommand::MoveTab(tab, choice) => {
                if self.has_tab(tab) {
                    self.move_reviewed(ClientMsg::MoveTabToWorkspace {
                        tab,
                        to: target(choice),
                    });
                }
            }
            WorkspaceCommand::MovePane(term, choice) => match self.mirror.workspace() {
                Some(ws) if only_terminal(&ws.tabs, term) => self.show_notice(ONLY_ONE_TAB),
                Some(_) => self.send(ClientMsg::MoveTerminalToWorkspace {
                    term,
                    to: target(choice),
                }),
                None => {}
            },
        }
    }

    pub(super) fn create_in_folder(
        &mut self,
        name: Option<WireName>,
        directory: witty_protocol::WirePath,
    ) {
        match self.profiles.default_launch(self.settings.get()) {
            Ok(launch) => {
                let msg = ClientMsg::CreateWorkspaceIn {
                    directory,
                    name,
                    launch,
                };
                if self.has_workspace() {
                    self.send(msg);
                } else if !self.empty.attaching() && self.send_attach(msg) {
                    self.close_overlay(true);
                }
            }
            Err(e) => self.show_notice(super::not_launched(&e)),
        }
    }

    /// Starts a new workspace named `name` (`None`: a generated name), its
    /// tab running the default profile: in switcher and single window mode
    /// this window shows it, in window mode a new window opens on it, and a
    /// window with no workspace attaches it in place. New Workspace, once
    /// named; New Window's shortcut in single window mode, unnamed.
    pub(super) fn start_new_workspace(&mut self, name: Option<WireName>) {
        if !self.has_workspace() {
            self.attach_new_here(self.settings.get().default_profile_index(), name);
            return;
        }
        let mode = self.settings.get().workspaces.window_mode;
        match self.profiles.default_launch(self.settings.get()) {
            Ok(launch) => self.carry_out(new_workspace(mode, self.mirror.focused(), launch, name)),
            Err(e) => self.show_notice(super::not_launched(&e)),
        }
    }

    fn carry_out(&mut self, outcome: WorkspaceOutcome) {
        match outcome {
            WorkspaceOutcome::Send(msg) => self.send(msg),
            WorkspaceOutcome::OpenWindow(id) => self.queue_window(id),
            // As New Window: its tab in the keyboard's terminal's folder.
            WorkspaceOutcome::NewWindow(name) => self.queue_launch(WindowTarget::NewWorkspace {
                cwd_from: self.key_target(),
                profile: None,
                name,
            }),
            WorkspaceOutcome::Raise(id) => {
                self.reveal_with_token(crate::raise::Bring::Workspace(id));
            }
            WorkspaceOutcome::Nothing => {}
        }
    }
}

/// The wire form of a menu's workspace choice.
fn target(choice: WorkspaceChoice) -> WorkspaceTarget {
    match choice {
        WorkspaceChoice::Existing(id) => WorkspaceTarget::Existing(id),
        WorkspaceChoice::New => WorkspaceTarget::New,
    }
}

/// What Move Tab to New Window or to a workspace does with a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MoveTabOutcome {
    /// Ask the server to move this tab.
    Move(TabId),
    /// The window has only this tab: say so ([`ONLY_ONE_TAB`]).
    OnlyTab,
    /// The workspace has no such tab (it is gone).
    Nothing,
}

/// What moving `tab` of `ws` to a new window does.
pub(super) fn move_tab_outcome(ws: &WorkspaceView, tab: TabId) -> MoveTabOutcome {
    if tab_index(&ws.tabs, tab).is_none() {
        MoveTabOutcome::Nothing
    } else if only_tab(&ws.tabs) {
        MoveTabOutcome::OnlyTab
    } else {
        MoveTabOutcome::Move(tab)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_protocol::{LayoutNode, SplitDir, TabView, WorkspaceId};

    fn t(n: u64) -> TerminalId {
        TerminalId::from(n)
    }

    #[test]
    fn new_terminal_target_follows_the_setting_and_the_profile() {
        let mut s = Settings::default();
        s.profiles = witty_config::default_profiles();
        let name = |i: usize| s.profiles[i].name.clone();
        let focused = Some(t(5));
        let at = |s: &Settings, cmd| new_terminal_target(s, &cmd, focused);
        assert_eq!(at(&s, Command::NewTab), None, "tab setting: the tab path");
        assert_eq!(at(&s, Command::NewTabWith(1)), None);
        let want = |p: String| {
            Some(WindowTarget::NewWorkspace {
                cwd_from: focused,
                profile: Some(p),
                name: None,
            })
        };
        let (default, second) = (name(s.default_profile_index()), name(1));
        s.new_terminal = NewTerminal::Window;
        assert_eq!(at(&s, Command::NewTab), want(default));
        assert_eq!(at(&s, Command::NewTabWith(1)), want(second));
        assert_eq!(at(&s, Command::NewTabWith(s.profiles.len())), None);
        assert_eq!(at(&s, Command::NewWindow), None);
    }

    fn tab(terms: &[u64]) -> TabView {
        let mut tab = TabView::default();
        if terms.len() > 1 {
            tab.layout_mut()
                .expect("terminal tab")
                .nodes
                .try_push(LayoutNode::Split {
                    dir: SplitDir::Right,
                    ratio: 0.5,
                })
                .expect("within the cap");
        }
        for &n in terms {
            tab.layout_mut()
                .expect("terminal tab")
                .nodes
                .try_push(LayoutNode::Leaf(t(n)))
                .expect("within the cap");
        }
        tab
    }

    #[test]
    fn moving_the_only_tab_to_a_new_window_shows_a_notice() {
        let mut one = WorkspaceView::default();
        one.tabs = [tab(&[1])].into();
        assert_eq!(
            move_tab_outcome(&one, TabId::default()),
            MoveTabOutcome::OnlyTab
        );
        assert_eq!(ONLY_ONE_TAB, "This window has only one tab.");
        let mut two = WorkspaceView::default();
        two.tabs = [tab(&[1]), tab(&[2])].into();
        two.tabs[1].id = TabId::from(8);
        assert_eq!(
            move_tab_outcome(&two, TabId::from(8)),
            MoveTabOutcome::Move(TabId::from(8))
        );
        assert_eq!(
            move_tab_outcome(&two, TabId::from(5)),
            MoveTabOutcome::Nothing
        );
    }

    #[test]
    fn menu_choices_map_to_wire_targets() {
        let id = WorkspaceId::from(3);
        assert_eq!(
            target(WorkspaceChoice::Existing(id)),
            WorkspaceTarget::Existing(id)
        );
        assert_eq!(target(WorkspaceChoice::New), WorkspaceTarget::New);
    }
}
