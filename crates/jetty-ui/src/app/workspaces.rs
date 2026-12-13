//! The window's side of workspaces: the server's workspace list and the
//! switcher entries made from it, the preferences the server needs (sent once
//! the connection is ready and again whenever the settings change them),
//! carrying out workspace commands (new, rename, open, moving tabs and panes
//! between workspaces; the Rename Workspace dialog is in `dialogs`).

use jetty_protocol::{
    ClientMsg, ClientPrefs, TabId, TerminalId, WireName, WorkspaceId, WorkspaceSummary,
    WorkspaceTarget, WorkspaceView,
};

use std::time::Instant;

use jetty_config::{NewTerminal, Settings};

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
    list: Vec<WorkspaceSummary>,
    /// `list` as the switcher, menus and palette show it; recomputed when
    /// the list or this window's workspace changes.
    pub(super) switcher: Vec<SwitcherEntry>,
    /// The preferences last sent to the server (`None`: not sent on this
    /// connection yet).
    sent_prefs: Option<ClientPrefs>,
}

impl WorkspacesUi {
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
                self.send(ClientMsg::MoveTabToNewWindow { tab });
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
        self.workspaces.list = list;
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
        self.workspaces.switcher = switcher_entries(&self.workspaces.list, current);
    }

    /// Shows the offer to move `term` to its new repo's workspace (ignored
    /// when auto workspace per repo is off here).
    pub(super) fn offer_repo_move(&mut self, term: TerminalId, repo_name: String) {
        let auto_on = self.settings.get().workspaces.auto_per_repo;
        self.toasts.offer(term, repo_name, Instant::now(), auto_on);
    }

    /// Draws the toast over the panes' bottom right corner (it never
    /// reflows the panes, and never covers a bar at the window's bottom)
    /// from the copy cached when the offer arrived (nothing is
    /// allocated here per frame), and asks for a repaint when it runs out
    /// or is dismissed. While a dialog is open its widgets are disabled (no
    /// focus, no clicks); tested in `app::dialogs`.
    pub(super) fn draw_toast(&mut self) {
        let now = Instant::now();
        let Some(toast) = self.toasts.visible(now) else {
            return;
        };
        let term = toast.term;
        let mut move_it = false;
        let mut close = false;
        // A modal dialog blocks the rest of the window: the toast, drawn
        // above it, takes no focus and no click while one is open.
        let enabled = !self.dialog.is_open();
        let panes = self
            .mirror
            .layout_area()
            .unwrap_or_else(|| self.ctx.content_rect());
        egui::Area::new(egui::Id::unique("jetty-repo-toast"))
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .fixed_pos(panes.right_bottom() + egui::vec2(-12.0, -12.0))
            .order(egui::Order::Foreground)
            .show(&self.ctx, |ui| {
                ui.add_enabled_ui(enabled, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(toast.text.as_str());
                            move_it = ui.button(toast.button.as_str()).clicked();
                            close = ui.small_button("\u{d7}").clicked();
                        });
                    });
                });
            });
        if move_it {
            self.send(ClientMsg::MoveTerminalToWorkspace {
                term,
                to: WorkspaceTarget::Repo,
            });
        }
        if move_it || close {
            self.toasts.dismiss();
            // Without a repaint the dismissed toast stays drawn until the
            // next event.
            self.ctx.request_repaint();
        } else if let Some(left) = self.toasts.remaining(now) {
            self.ctx.request_repaint_after(left);
        }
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
            WorkspaceCommand::Open(id) => {
                let outcome = open_workspace(mode, id, &self.workspaces.switcher);
                self.carry_out(outcome);
            }
            WorkspaceCommand::MoveTab(tab, choice) => {
                match self.mirror.workspace().map(|ws| move_tab_outcome(ws, tab)) {
                    Some(MoveTabOutcome::Move(tab)) => self.send(ClientMsg::MoveTabToWorkspace {
                        tab,
                        to: target(choice),
                    }),
                    Some(MoveTabOutcome::OnlyTab) => self.show_notice(ONLY_ONE_TAB),
                    Some(MoveTabOutcome::Nothing) | None => {}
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
            WorkspaceOutcome::Notice(text) => self.show_notice(text),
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

/// What moving `tab` of `ws` (to a new window or a workspace) does.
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
    use jetty_protocol::{LayoutNode, SplitDir, TabView, WorkspaceId};

    fn t(n: u64) -> TerminalId {
        TerminalId::from(n)
    }

    #[test]
    fn new_terminal_target_follows_the_setting_and_the_profile() {
        let mut s = Settings::default();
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
            tab.layout
                .nodes
                .try_push(LayoutNode::Split {
                    dir: SplitDir::Right,
                    ratio: 0.5,
                })
                .expect("within the cap");
        }
        for &n in terms {
            tab.layout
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
