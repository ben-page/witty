//! Only Prepare carries the original command. Reviews, cancellations, and prompts
//! reuse that request and its original status generation across frames.
use witty_protocol::{
    ClientMsg, GitOpen, TabContentView, TabId, WorkspaceId, WorkspaceView,
    write::{Command, Request, remote},
};

use super::super::{Action, GitUi, View};
use super::{Intent, State};

impl From<Intent> for Action {
    fn from(i: Intent) -> Self {
        match i {
            Intent::Review(i) => Self::Review(i),
            Intent::Issue(url) => Self::Issue(url),
            Intent::Parent(path) => Self::Open(GitOpen::Folder(path), false),
            Intent::Open(path) => Self::Open(GitOpen::Folder(path), true),
            Intent::Shell(path) => Self::Shell(path),
            intent => Self::Write(Box::new(intent)),
        }
    }
}

impl GitUi {
    pub(in crate::app) fn resume(&mut self, ws: WorkspaceId, tab: TabId) -> Option<ClientMsg> {
        let view = self.views.get(&tab)?;
        if self.active != Some(tab)
            || self.workspace != Some(ws)
            || !view.checked
            || view.pending.is_some()
            || view.error.is_some()
        {
            return None;
        }
        let state = self
            .edits
            .entry((ws, tab, view.folder.clone()))
            .or_default();
        if state.recovered
            || state.request.is_some()
            || (view.board.is_none() && view.folder.is_some() && !state.running)
        {
            return None;
        }
        state.recovered = true;
        self.serial += 1;
        state.request = Some(self.serial);
        state.generation = 0;
        Some(ClientMsg::GitAction {
            workspace: ws,
            tab,
            request: self.serial,
            generation: 0,
            command: Box::new(Command::Recover),
        })
    }

    pub(in crate::app::git) fn send_intent(&mut self, intent: Intent) -> Option<ClientMsg> {
        let (workspace, tab) = (self.workspace?, self.active?);
        let view = self.views.get(&tab)?;
        let state = self
            .edits
            .entry((workspace, tab, view.folder.clone()))
            .or_default();
        let review_files = matches!(intent, Intent::FolderFiles(_));
        let command = state.command(intent)?;
        let (request, generation) = match command {
            Command::Reply { .. } | Command::Confirm(_) | Command::Cancel(_) => {
                if let Some(launch) = &mut state.checkout {
                    match command {
                        Command::Confirm(id) if id == state.operation => launch.confirm(),
                        Command::Cancel(_) => state.checkout = None,
                        _ => {}
                    }
                }
                state.direct_index = false;
                state.declined_review =
                    state.review.is_some() && matches!(command, Command::Cancel(_));
                state.review = None;
                state.prompt = None;
                state.progress = if matches!(command, Command::Cancel(_)) {
                    "Stopping Git…"
                } else {
                    "Waiting for Git…"
                }
                .into();
                (state.request?, state.generation)
            }
            Command::Prepare(_) => {
                if state.running {
                    return None;
                }
                self.serial += 1;
                state.begin(self.serial, view, &command);
                state.direct_index &= !review_files;
                (self.serial, state.generation)
            }
            Command::Recover => return None,
        };
        Some(ClientMsg::GitAction {
            workspace,
            tab,
            request,
            generation,
            command: Box::new(command),
        })
    }

    /// The server may move a tab or its entire workspace. Keep drafts when the user
    /// merely changes the active checkout. Retire them on a confirmed departure.
    pub(in crate::app::git) fn reconcile_edits(&mut self, ws: &WorkspaceView) {
        let active = ws.tabs.get(ws.active_tab as usize);
        self.edits.retain(|(workspace, tab, folder), s| {
            if *workspace != ws.id {
                if self.workspace == Some(*workspace) {
                    s.leave();
                    s.detach();
                }
                return s.dirty() || s.running || s.outcome.is_some();
            }
            let Some(target) = ws.tabs.iter().find(|t| t.id == *tab) else {
                return false;
            };
            let TabContentView::Git { folder: root, .. } = &target.content else {
                return false;
            };
            if active.is_none_or(|t| t.id != *tab) || root != folder {
                s.leave();
                return s.dirty() || s.running || s.outcome.is_some();
            }
            true
        });
    }
}

fn index_edit(command: &Command) -> bool {
    use witty_protocol::write::stage::{Action, Request as Edit};
    let Command::Prepare(Request::Stage(edit)) = command else {
        return false;
    };
    matches!(
        edit.as_ref(),
        Edit::Files {
            action: Action::Stage | Action::Unstage,
            ..
        } | Edit::Partial {
            action: Action::Stage | Action::Unstage,
            ..
        }
    )
}

impl State {
    fn command(&mut self, intent: Intent) -> Option<Command> {
        Some(match intent {
            Intent::Compose => return self.stage.compose().and_then(|i| self.command(i)),
            Intent::Stage(req) | Intent::FolderFiles(req) => {
                Command::Prepare(Request::Stage(Box::new(req)))
            }
            Intent::Manage(req) => Command::Prepare(Request::Manage(Box::new(req))),
            Intent::Integration(req) => Command::Prepare(Request::Integration(Box::new(req))),
            Intent::Rewrite(req) => Command::Prepare(Request::Rewrite(Box::new(req))),
            Intent::Recovery(req) => Command::Prepare(Request::Recovery(Box::new(req))),
            Intent::Extensions(req) => Command::Prepare(Request::Extensions(Box::new(req))),
            Intent::Local(req) => Command::Prepare(Request::Local(Box::new(req))),
            Intent::Remote(req) => Command::Prepare(Request::Remote(Box::new(req))),
            Intent::Control(c) => c,
            Intent::Issue(_)
            | Intent::Review(_)
            | Intent::Open(_)
            | Intent::Parent(_)
            | Intent::Shell(_) => return None,
        })
    }

    fn begin(&mut self, request: u64, view: &View, command: &Command) {
        self.checkout = match (command, view.board.as_ref()) {
            (Command::Prepare(Request::Manage(req)), Some(board)) => {
                self.manage.draft.prepare(&board.data, req)
            }
            _ => None,
        };
        self.generation = view.generation;
        self.recovered = true;
        self.direct_index = index_edit(command);
        self.show_details = false;
        self.running = true;
        self.operation = 0;
        self.request = Some(request);
        self.progress = "Checking…".into();
        if let Command::Prepare(r) = command {
            if let Request::Remote(remote) = r
                && matches!(remote.as_ref(), remote::Request::New { .. })
            {
                self.generation = 0;
            }
            self.submit = Some(r.clone());
        }
    }

    fn leave(&mut self) {
        self.comparing = None;
        if let Some(launch) = &mut self.checkout {
            launch.leave();
        }
        self.review = None;
        self.prompt = None;
        self.rewrite.reset();
        self.recovery.reset();
        self.extensions.reset();
        self.local.reset();
        self.remote.reset();
        self.manage.reset();
        self.stage.reset();
        self.integration.reset();
    }
    pub(in crate::app::git) fn detach(&mut self) {
        self.checkout = None;
        self.direct_index = false;
        self.recovered = false;
        self.request = None;
        self.operation = 0;
        self.prompt = None;
        self.review = None;
        self.progress.clear();
    }
}
