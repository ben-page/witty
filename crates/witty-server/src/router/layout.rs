//! Layout commands that read a folder before the model changes the layout: a
//! new tab, a split and the Scratch Terminal. The model changes that need
//! nothing from the OS (focus, tab order, ratios, promotion) go straight to it
//! from [`Router::command`]. Also the notice for a terminal refused because
//! its workspace is full (`Effect::WorkspaceFull`, #368).

use witty_core::{Effect, SplitDir, TerminalId, WorkspaceId};
use witty_protocol::{MAX_WORKSPACE_TERMINALS, ServerMsg, WireName};

use super::Router;

// The notice names the cap in words.
const _: () = assert!(MAX_WORKSPACE_TERMINALS == 1024);

/// What a window is told when workspace `name` refused a new terminal.
fn full_notice(name: &str) -> String {
    format!("Workspace “{name}” is full: it holds 1,024 terminals, the most a workspace can.")
}

impl Router {
    /// Bind a terminal context only in the workspace which requested it. Git still needs explicit
    /// approval before the first read, including for folders reported by a shell.
    pub(super) fn open_git(
        &mut self,
        window: witty_core::WindowId,
        ws: WorkspaceId,
        target: witty_protocol::GitOpen,
        another: bool,
    ) -> Vec<Effect> {
        use witty_protocol::GitOpen;
        let browser = matches!(target, GitOpen::Browser(_) | GitOpen::BrowserFolder(_));
        let (folder, source) = match target {
            GitOpen::Terminal(t) | GitOpen::Browser(Some(t)) => {
                let t = TerminalId::from(t);
                if self.model.workspace_of(t) != Some(ws) {
                    return Vec::new();
                }
                let git = self
                    .model
                    .terminal(t)
                    .and_then(|i| i.context.as_ref()?.git.as_ref())
                    .filter(|_| !self.links.remote_folder(t));
                let folder = git.map(|g| {
                    g.worktree
                        .clone()
                        .unwrap_or_else(|| g.repo.as_str().to_owned())
                });
                (folder, Some(t))
            }
            GitOpen::Worktree { tab, path } => {
                return self.select_worktree(window, ws, tab.into(), path.into_string(), another);
            }
            GitOpen::Picker | GitOpen::Browser(None) => (None, None),
            GitOpen::Folder(path) | GitOpen::BrowserFolder(path) => {
                (Some(path.into_string()), None)
            }
        };
        // A shell may report an unusable path. Offer the picker in that case.
        let folder = folder.filter(|p| source.is_none() || witty_core::git::valid_folder(p));
        let mut tab = witty_core::GitTab::new(folder, source);
        if browser {
            tab.page = witty_core::GitPage::Browser;
        }
        self.model.open_git(ws, tab, another)
    }

    /// A new tab in `ws`, in the folder of `cwd_from` when it has one.
    pub(super) fn new_tab(
        &mut self,
        window: witty_core::WindowId,
        ws: WorkspaceId,
        cwd_from: Option<witty_protocol::TerminalId>,
    ) -> Vec<Effect> {
        if self.model.workspaces().any(|wk| wk.directory.is_some()) {
            let spec = witty_protocol::LaunchSpec {
                cwd: cwd_from.map_or_default(witty_protocol::LaunchCwd::FromTerminal),
                ..witty_protocol::LaunchSpec::default()
            };
            return self.launch(window, ws, &spec, &witty_protocol::LaunchPlace::NewTab);
        }
        let cwd = match cwd_from {
            Some(t) => self.known_cwd(t.into()),
            None => self.git_worktree(window, ws),
        };
        self.model.new_tab(ws, cwd)
    }

    /// Splits terminal `t` of `ws`.
    pub(super) fn split(&mut self, ws: WorkspaceId, t: TerminalId, dir: SplitDir) -> Vec<Effect> {
        self.drop_ended_programs_cwd(t);
        // Only asked of the OS when the shell reported no folder.
        let live = self
            .model
            .terminal(t)
            .is_some_and(|i| !i.cwd.is_reported())
            .then(|| self.io_cwd(t))
            .flatten();
        self.model.split(ws, t, dir, live)
    }

    /// Shows or hides `ws`'s Scratch Terminal, started in the active tab's
    /// focused terminal's folder.
    pub(super) fn toggle_scratch(&mut self, ws: WorkspaceId) -> Vec<Effect> {
        let from = self
            .model
            .workspace(ws)
            .and_then(|wk| wk.tabs.get(wk.active_tab))
            .and_then(witty_core::Tab::focused);
        if let Some(t) = from {
            self.drop_ended_programs_cwd(t);
        }
        // Only asked of the OS when the shell reported no folder.
        let live = from
            .filter(|t| {
                self.model
                    .terminal(*t)
                    .is_some_and(|i| !i.cwd.is_reported())
            })
            .and_then(|t| self.io_cwd(t));
        self.model.toggle_scratch(ws, live)
    }

    /// Workspace `ws` refused a terminal or a Git tab: the window showing it is told, or, when it is detached, every
    /// window, empty ones included (the requester is not known here).
    pub(super) fn workspace_full(&mut self, ws: WorkspaceId, git: bool) {
        let Some(wk) = self.model.workspace(ws) else {
            return;
        };
        let name = WireName::cut(wk.name.as_str());
        let msg = ServerMsg::notice(if git {
            format!(
                "Workspace “{name}” already has {} Git tabs. Close one to open another.",
                witty_core::MAX_GIT_TABS
            )
        } else {
            full_notice(name.as_str())
        });
        match wk.shown_in {
            Some(w) => self.connections.send(w, msg),
            None => self.connections.tell_windows(&msg),
        }
    }
}

#[cfg(test)]
mod tests;
