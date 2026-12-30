//! Workspaces in the router: each window's workspace preferences, the list of
//! every workspace sent to every client, switching a window's workspace,
//! renaming, moving tabs and terminals between workspaces, and auto workspace
//! per repo. `ownership` handles directory bindings and window membership.
//!
//! Where a moved tab or terminal ends up for the user follows ADR-0028
//! ([`Router::deliver`]): it stays in view when its destination is this
//! window's, and a detached destination opens in a new window (window mode)
//! or, when asked to follow, replaces this window's workspace (switcher
//! mode). Otherwise it is out of the window's sight, and the window is told
//! where it went (`ServerMsg::Placed`).
//!
//! Auto placement waits for the new tab's repo (ADR-0028): the tab is
//! created when the context service answers a probe for its folder, or after
//! `Intervals::placement_wait` in the window's workspace.

mod ownership;

use std::collections::BTreeMap;
use std::time::Instant;

use witty_core::{
    ContextFolder, Effect, Launch, Model, SessionId, TabId, TerminalContext, TerminalId, WindowId,
    WorkspaceDest, WorkspaceId,
};
use witty_protocol::{
    AttachTo, ClientPrefs, LaunchSpec, MAX_WORKSPACES, PlacedView, ServerMsg, WindowModeView,
    WireName, WirePath, WireToken, WireVec, WorkspaceSummary, WorkspaceTarget,
};

use super::Router;
use super::launch::model_launch;
pub(super) use super::placement::{PendingTab, PendingWhat};

/// The first terminal `fx` starts.
fn spawned(fx: &[Effect]) -> Option<TerminalId> {
    fx.iter().find_map(|e| match e {
        Effect::SpawnTerminal { id, .. } => Some(*id),
        _ => None,
    })
}

/// Whether `fx` refuses what was asked because its workspace is full: then
/// nothing moved or was placed, so nothing is delivered (the refusal's notice
/// says why).
fn refused(fx: &[Effect]) -> bool {
    fx.iter()
        .any(|e| matches!(e, Effect::WorkspaceFull(_) | Effect::GitTabsFull(_)))
}

/// Whether a move to `dest` follows it in switcher mode: "Move to
/// *repo* workspace" does; a move picked from a menu does not.
fn follows(dest: WorkspaceDest) -> bool {
    matches!(dest, WorkspaceDest::Repo)
}

/// What a launch that reattached workspace `name` says while `more` other
/// workspaces are still detached: closing a window detaches its workspace,
/// so they would otherwise pile up unseen.
fn reattach_notice(name: &str, more: usize) -> String {
    format!("Reattached {name} ({more} more detached)")
}

/// Every workspace, in id order, as the list clients show, and whether it was cut: the list stops at
/// [`MAX_WORKSPACES`] (#123). `needs_you` counts each workspace's terminals that need the user
/// ([`needs_you_by_workspace`](Router::needs_you_by_workspace)).
pub(super) fn workspace_summaries(
    model: &Model,
    needs_you: &BTreeMap<WorkspaceId, u32>,
) -> (WireVec<WorkspaceSummary, MAX_WORKSPACES>, bool) {
    let mut all = model.workspaces();
    let list: Vec<WorkspaceSummary> = all
        .by_ref()
        .take(MAX_WORKSPACES)
        .map(|wk| WorkspaceSummary {
            id: wk.id.into(),
            name: WireName::cut(wk.name.as_str()),
            shown: wk.shown_in.is_some(),
            owner: wk.shown_in.or(wk.parked_in).map(Into::into),
            has_git: wk.tabs.iter().any(|tab| tab.git().is_some()),
            directory: wk.directory.as_deref().and_then(WirePath::new),
            repo: wk.repo.as_ref().and_then(|r| WirePath::new(r.as_str())),
            tabs: u32::try_from(wk.tabs.len()).unwrap_or(u32::MAX),
            needs_you: needs_you.get(&wk.id).copied().unwrap_or_default(),
        })
        .collect();
    let cut = all.next().is_some();
    (WireVec::cut(list), cut)
}

impl Router {
    /// Shows a workspace in window `w` as `AttachTo::Default` does: the most
    /// recently detached one, else a new one with `cwd` and `launch`. Returns
    /// the model's answer (`None` when `w` already shows one) and, when it
    /// reattached one while others are still detached, the notice to send `w`
    /// once it is registered.
    pub(super) fn attach_default(
        &mut self,
        w: WindowId,
        cwd: Option<String>,
        launch: Launch,
    ) -> Option<(WorkspaceId, Vec<Effect>, Option<String>)> {
        let before = self.unassigned_count();
        let (ws, fx) = self.model.attach_window_with(w, cwd, launch)?;
        let more = self.unassigned_count();
        let notice = (more < before && more > 0)
            .then(|| {
                self.model
                    .workspace(ws)
                    .map(|wk| reattach_notice(&wk.name, more))
            })
            .flatten();
        Some((ws, fx, notice))
    }

    /// Window `w`'s workspace preferences, as its client resolved them. When
    /// auto workspace per repo turns on, its workspace may adopt its repo now
    /// (the prefs may arrive after the context). With it on, adoption also
    /// follows every first context and change of repo
    /// ([`on_context`](Self::on_context)); prefs sent again with it still on
    /// adopt nothing.
    pub(super) fn set_prefs(&mut self, w: WindowId, p: ClientPrefs) {
        let Some(c) = self.connections.get_mut(w) else {
            return;
        };
        let Some(ws) = c.shows().map(|s| s.workspace) else {
            return;
        };
        let turned_on = p.auto_workspace_per_repo && !c.prefs().auto_workspace_per_repo;
        let mode = p.window_mode;
        let previous = c.prefs().window_mode;
        c.set_prefs(p);
        if mode != previous {
            self.change_window_mode(w, mode);
        }
        if turned_on {
            self.maybe_adopt(ws);
        }
    }

    /// Whether window `w` has auto workspace per repo on.
    pub(super) fn auto_on(&self, w: WindowId) -> bool {
        self.connections
            .get(w)
            .is_some_and(|c| c.shows().is_some() && c.prefs().auto_workspace_per_repo)
    }

    /// Makes `ws` its only terminal's repo's workspace, when the window
    /// showing it has auto workspace per repo on (the model decides whether
    /// it can: one terminal, in a repo no workspace has yet; a workspace
    /// that has a repo follows its lone terminal into another).
    /// Called when auto turns on and whenever a terminal's repo changes,
    /// including a repo it entered after its first context.
    pub(super) fn maybe_adopt(&mut self, ws: WorkspaceId) {
        let shown = self.model.workspace(ws).and_then(|wk| wk.shown_in);
        if !shown.is_some_and(|w| self.auto_on(w)) {
            return;
        }
        let fx = self.model.adopt_repo(ws);
        self.apply(fx);
    }

    /// Reopens closed `session` for window `w` (showing `ws`): with auto
    /// workspace per repo on, placed by its folder's repo, else in `ws`.
    /// Returns the effects to apply now.
    pub(super) fn reopen_in(
        &mut self,
        w: WindowId,
        ws: WorkspaceId,
        session: SessionId,
        rerun: bool,
        launch: Option<Launch>,
    ) -> Vec<Effect> {
        if !self.places_by_folder(w) {
            return self.model.reopen_closed(ws, session, rerun, launch);
        }
        let Some(cwd) = self
            .model
            .recently_closed()
            .iter()
            .find(|r| r.id == session)
            .map(|r| r.cwd.clone())
        else {
            return Vec::new();
        };
        let what = PendingWhat::Reopen {
            session,
            rerun,
            launch,
        };
        self.request_tab(w, ws, cwd.map(ContextFolder::as_given), what, None);
        Vec::new()
    }

    /// A new tab for window `w` (showing `ws`) in `folder`, placed by its
    /// repo. With `known` (the context of the terminal `folder` was taken
    /// from, when it answers it) or no folder it is placed at once; otherwise the context
    /// service is asked, and the tab waits for the answer
    /// ([`place_tab`](Self::place_tab)) or `Intervals::placement_wait`
    /// ([`expire_placements`](Self::expire_placements)).
    pub(super) fn request_tab(
        &mut self,
        w: WindowId,
        ws: WorkspaceId,
        folder: Option<ContextFolder>,
        what: PendingWhat,
        known: Option<TerminalContext>,
    ) {
        let p = PendingTab {
            window: w,
            workspace: ws,
            cwd: folder.as_ref().map(|f| f.logical.clone()),
            what,
        };
        let Some(folder) = folder.filter(|_| known.is_none()) else {
            self.place_tab(p, known);
            return;
        };
        let id = self.placement.wait(p, self.now.at);
        self.context.probe(id, folder);
    }

    /// Creates pending tab `p` in the workspace of `ctx`'s repo (created
    /// when missing), else in the workspace its window showed (if that
    /// workspace is gone, the tab is dropped). The new terminal starts with
    /// `ctx`. A tab placed by its repo is then delivered to its window, if
    /// still attached (following in switcher mode), unless its workspace was
    /// full and refused it.
    pub(super) fn place_tab(&mut self, p: PendingTab, ctx: Option<TerminalContext>) {
        if let PendingWhat::Reopen { session, .. } = &p.what
            && !self
                .model
                .recently_closed()
                .iter()
                .any(|r| r.id == *session)
        {
            // Reopened meanwhile (a second request for the same session).
            return;
        }
        let mut git = ctx.as_ref().and_then(|c| c.git.as_ref());
        // Decide before creating a workspace or taking a closed session. An
        // old window can neither open another window nor leave its own tabs.
        // Explicit bindings work even when automatic creation of repo workspaces is off.
        git = git.filter(|g| self.auto_on(p.window) || self.has_directory_binding(&g.repo));
        let mut redirected = false;
        if self.connections.must_stay_visible(p.window) {
            if let Some(g) = git
                && self
                    .model
                    .repo_workspace(&g.repo)
                    .and_then(|id| self.model.workspace(id)?.shown_in)
                    .is_none()
            {
                git = None;
                redirected = true;
            }
            if git.is_none()
                && self
                    .model
                    .workspace(p.workspace)
                    .and_then(|ws| ws.shown_in)
                    .is_none()
            {
                self.connections.send(p.window, ServerMsg::notice(
                    "Could not open the tab because its original workspace is no longer visible."));
                return;
            }
        }
        let by_repo = git.is_some();
        let placed = match (git, p.what) {
            (Some(g), PendingWhat::Launch(launch)) => {
                Some(self.model.new_tab_in_repo(g, p.cwd, launch, self.now.unix))
            }
            // `None` only for a session no longer in Recently closed, which the guard above returned for.
            (
                Some(g),
                PendingWhat::Reopen {
                    session,
                    rerun,
                    launch,
                },
            ) => self
                .model
                .reopen_closed_in_repo(g, session, rerun, launch, self.now.unix),
            (None, what) if self.model.workspace(p.workspace).is_some() => {
                let fx = match what {
                    PendingWhat::Launch(launch) => {
                        self.model.new_tab_with(p.workspace, p.cwd, launch)
                    }
                    PendingWhat::Reopen {
                        session,
                        rerun,
                        launch,
                    } => self
                        .model
                        .reopen_closed(p.workspace, session, rerun, launch),
                };
                Some((p.workspace, fx))
            }
            (None, _) => {
                tracing::warn!(
                    window = p.window.get(),
                    workspace = p.workspace.get(),
                    "the workspace of a pending tab closed; tab not created"
                );
                return;
            }
        };
        let Some((dest, fx)) = placed else {
            return;
        };
        let spawned_id = spawned(&fx);
        if let (Some(t), Some(ctx)) = (spawned_id, ctx) {
            self.model.set_context(t, ctx);
        }
        let full = refused(&fx);
        self.apply(fx);
        if redirected && spawned_id.is_some_and(|t| self.terminals.contains(t)) {
            self.connections.send(
                p.window,
                ServerMsg::notice(
                    "Opened the tab in its original workspace because the upgrade did not finish.",
                ),
            );
        }
        // Only a tab placed by its repo is followed. One that fell back to
        // the workspace it was asked from stays there: if the window left
        // that workspace meanwhile, it is not pulled back (no jumps).
        if by_repo && !full && self.connections.shows(p.window).is_some() {
            self.deliver(p.window, dest, true, PlacedView::Opened, None);
        }
    }

    /// Places every pending tab whose wait is over, without a repo.
    pub(super) fn expire_placements(&mut self) {
        for p in self.placement.due(self.now.at) {
            self.place_tab(p, None);
        }
    }

    /// The earliest deadline of a pending tab.
    /// None while an upgrade runs: the tabs wait for its end (see `takeover`).
    pub(super) fn next_placement(&self) -> Option<Instant> {
        if self.takeover.is_active() {
            return None;
        }
        self.placement.next_deadline()
    }

    /// Gives every client the workspace list when it differs from the one
    /// last sent.
    pub(super) fn publish_workspaces(&mut self) {
        self.placement
            .directories
            .retain(|_, id| self.model.workspace(*id).is_some());
        let (list, cut) = workspace_summaries(&self.model, &self.needs_you_by_workspace());
        self.overview.note_workspaces_cut(cut);
        self.connections.publish_workspaces(list);
    }

    /// Gives client `w` the current workspace list (a client that just
    /// attached gets it even when the list did not change).
    pub(super) fn give_workspaces(&mut self, w: WindowId) {
        self.publish_workspaces();
        self.connections.give_workspaces(w);
    }

    /// A window kept on its old build cannot open another window to get
    /// these terminals back. Warn the affected window even for a tray action.
    pub(super) fn refuse_detach(&mut self, w: WindowId) -> bool {
        if !self.connections.get(w).is_some_and(|c| c.upgrade_aborted) {
            return false;
        }
        self.connections.send(
            w,
            ServerMsg::notice(
                "The upgrade did not finish. Launch the new build before moving these terminals out of view.",
            ),
        );
        true
    }

    /// Shows workspace `to` in window `w`: a detached one replaces `w`'s
    /// workspace (which is detached), one shown in another window is swapped
    /// with `w`'s (ADR-0028), and `NewWorkspace` starts a new one with
    /// one tab running `launch` (its folder as for `Attach`), named as asked. `Default`, an
    /// unknown or closed workspace, and `w`'s own change nothing.
    pub(super) fn switch_workspace(
        &mut self,
        w: WindowId,
        to: &AttachTo,
        launch: Option<&LaunchSpec>,
    ) {
        let Some(cur) = self.connections.workspace_of(w) else {
            return;
        };
        let now = self.now.unix;
        let (other, fx) = match to {
            AttachTo::Workspace(id) => {
                let to = WorkspaceId::from(*id);
                if self
                    .model
                    .workspace(to)
                    .is_some_and(|ws| ws.shown_in.is_none())
                    && self.refuse_detach(w)
                {
                    return;
                }
                let Some((swapped, fx)) = self.model.switch_window(w, to, now) else {
                    return;
                };
                self.set_client_workspace(w, to);
                if let Some(w2) = swapped {
                    self.set_client_workspace(w2, cur);
                }
                (swapped, fx)
            }
            AttachTo::NewWorkspace { cwd_from, name } => {
                if self.refuse_detach(w) {
                    return;
                }
                let cwd = self.new_workspace_cwd(launch, *cwd_from);
                let launch = launch.map_or_default(model_launch);
                let Some((ws, fx)) = self.new_named_workspace(name.as_deref(), |m| {
                    m.switch_window_to_new(w, cwd, launch, now)
                }) else {
                    return;
                };
                self.set_client_workspace(w, ws);
                (None, fx)
            }
            // Not a workspace to switch to.
            AttachTo::Default
            | AttachTo::Profiles
            | AttachTo::Overview
            | AttachTo::Tray { .. }
            | AttachTo::Handoff { .. } => {
                return;
            }
        };
        self.finish_switch(w, cur, other, fx);
    }

    pub(super) fn open_layout(
        &mut self,
        w: WindowId,
        cur: WorkspaceId,
        name: &str,
        nodes: Vec<witty_protocol::LayoutLaunch>,
    ) {
        use witty_core::LaunchNode;
        use witty_protocol::LayoutLaunch;
        if self.refuse_detach(w) {
            return;
        }
        let now = self.now.unix;
        let mut flags = Vec::new();
        let nodes = nodes
            .into_iter()
            .map(|n| match n {
                LayoutLaunch::Split { dir, ratio } => LaunchNode::Split {
                    dir: dir.into(),
                    ratio,
                },
                LayoutLaunch::Pane {
                    spec,
                    activity,
                    layer,
                } => {
                    flags.push(activity);
                    LaunchNode::Pane {
                        layer: layer.map(Into::into),
                        launch: model_launch(&spec),
                        cwd: super::launch::path_of(&spec),
                    }
                }
            })
            .collect();
        let Some((ws, fx)) =
            self.new_named_workspace(Some(name), |m| m.switch_to_layout(w, nodes, now))
        else {
            return;
        };
        let choices = WireVec::cut(
            fx.iter()
                .filter_map(|e| match e {
                    Effect::SpawnTerminal { id, .. } => Some((*id).into()),
                    _ => None,
                })
                .zip(flags)
                .collect(),
        );
        self.set_client_workspace(w, ws);
        self.finish_switch(w, cur, None, fx);
        self.connections.send(
            w,
            ServerMsg::LayoutPanels {
                workspace: ws.into(),
                choices,
            },
        );
    }

    fn finish_switch(
        &mut self,
        w: WindowId,
        cur: WorkspaceId,
        other: Option<WindowId>,
        fx: Vec<Effect>,
    ) {
        // A drop from either window named a tab of the workspace it showed.
        self.cancel_drop_from(w);
        if let Some(w2) = other {
            self.cancel_drop_from(w2);
        }
        // Without a swap `w`'s former terminals go out of view: note their
        // folders now, as `detach` does.
        if other.is_none() {
            if self
                .connections
                .delivery_mode(w)
                .is_some_and(WindowModeView::switches)
            {
                self.model.park_workspace(cur, w);
            }
            let terms = self.connections.terms_of(w);
            self.observe_cwds(&terms);
        }
        self.apply(fx);
    }

    /// Records that client `w` now shows workspace `ws`.
    pub(super) fn set_client_workspace(&mut self, w: WindowId, ws: WorkspaceId) {
        if let Some(s) = self.connections.shows_mut(w) {
            s.workspace = ws;
        }
    }

    /// Names workspace `ws` (any workspace, shown or not, as the switcher
    /// list offers them). An empty name changes nothing.
    pub(super) fn rename_workspace(&mut self, ws: WorkspaceId, name: String) {
        let fx = self.model.rename_workspace(ws, name);
        self.apply(fx);
    }

    /// Moves `tab`, in whichever workspace holds it (a window's own, or any
    /// from the Overview), to `to`, then delivers it to requester `w`. An
    /// unknown tab, its workspace's only tab, or a destination that
    /// is its own workspace changes nothing; a full destination changes
    /// nothing either, and only its notice is sent.
    pub(super) fn move_tab(&mut self, w: WindowId, tab: TabId, to: &WorkspaceTarget) {
        if self.refuse_detach(w) {
            return;
        }
        let Some(ws) = self.model.workspace_of_tab(tab) else {
            return;
        };
        if self.busy_scratch_blocks_move(w, ws, tab) {
            return;
        }
        let dest = WorkspaceDest::from(to);
        let terms = self
            .model
            .workspace(ws)
            .and_then(|wk| wk.tabs.iter().find(|t| t.id == tab))
            .map_or_default(witty_core::Tab::terminals);
        let Some((to, fx)) = self.model.move_tab_to(ws, tab, dest, self.now.unix) else {
            return;
        };
        if refused(&fx) {
            self.apply(fx);
            return;
        }
        // They may go out of view: note their folders now.
        self.observe_cwds(&terms);
        let fx = self.follow_last_tab(to, fx);
        self.apply(fx);
        self.deliver(w, to, follows(dest), PlacedView::Moved, None);
    }

    /// Moves live terminal `t`, in whichever workspace holds it, to
    /// `to` (alone in its tab, the tab goes; from a split, it becomes a new
    /// tab), then delivers it to requester `w`. The scratch terminal,
    /// its workspace's only terminal, or a destination that is its own
    /// workspace changes nothing; a full destination changes nothing either,
    /// and only its notice is sent.
    pub(super) fn move_terminal(&mut self, w: WindowId, t: TerminalId, to: &WorkspaceTarget) {
        if self.refuse_detach(w) {
            return;
        }
        let dest = WorkspaceDest::from(to);
        if !self.terminals.contains(t) {
            return;
        }
        let Some((to, fx)) = self
            .model
            .move_terminal_to_workspace(t, dest, self.now.unix)
        else {
            return;
        };
        if refused(&fx) {
            self.apply(fx);
            return;
        }
        // It may go out of view: note its folder now.
        self.observe_cwds(&[t]);
        self.apply(fx);
        self.deliver(w, to, follows(dest), PlacedView::Moved, None);
    }

    /// Where something connection `w` moved, placed or revealed into
    /// workspace `dest` is seen (ADR-0028). Shown in `w`: nothing
    /// more. Shown in another window: `w` is told that `what` happened to it
    /// ([`tell_placed`](Self::tell_placed)). Detached: in window mode `w` is
    /// told to open a window for it ([`open_window`](Self::open_window),
    /// raised with `activation_token`); in switcher and single window mode `w`
    /// switches to it when `follow` (auto placement, "Move to *repo*
    /// workspace", a reveal), else it stays detached in the switcher list (a
    /// move picked from a menu) and `w` is told that. So for a detached `dest`
    /// that is followed, `what` is never said. An empty window counts as in
    /// switcher mode (it shows the workspace in place) or single, the tray as
    /// in window mode ([`delivery_mode`](Self::delivery_mode)).
    pub(super) fn deliver(
        &mut self,
        w: WindowId,
        dest: WorkspaceId,
        follow: bool,
        what: PlacedView,
        activation_token: Option<WireToken>,
    ) {
        let Some(wk) = self.model.workspace(dest) else {
            return;
        };
        if let Some(owner) = wk.parked_in.filter(|&owner| owner != w) {
            // Follow a hidden workspace in the window it belongs to. Explicit moves
            // alone transfer ownership across windows.
            if follow && !self.connections.must_stay_visible(owner) {
                self.show_in_place(owner, dest);
                self.connections
                    .send(owner, ServerMsg::raise(activation_token));
            } else {
                self.tell_placed(w, dest, what);
            }
            return;
        }
        match wk.shown_in {
            Some(shown) if shown == w => {}
            Some(_) => self.tell_placed(w, dest, what),
            None => match self.connections.delivery_mode(w) {
                Some(WindowModeView::Window) => self.open_window(w, dest, activation_token),
                Some(mode) if mode.switches() && follow => self.show_in_place(w, dest),
                Some(WindowModeView::Switcher | WindowModeView::Single) => {
                    if wk.parked_in.is_none() {
                        self.model.park_workspace(dest, w);
                        self.publish_workspaces();
                    }
                    self.tell_placed(w, dest, what);
                }
                None => {}
            },
        }
    }

    /// Tells connection `w` that what it moved or opened (`what`) is in
    /// workspace `dest`, which `w` does not show and opens no window for.
    fn tell_placed(&mut self, w: WindowId, dest: WorkspaceId, what: PlacedView) {
        let Some(wk) = self.model.workspace(dest) else {
            return;
        };
        let msg = ServerMsg::Placed {
            workspace: dest.into(),
            name: WireName::cut(wk.name.as_str()),
            what,
            elsewhere: wk.shown_in.is_some() || wk.parked_in.is_some_and(|owner| owner != w),
        };
        self.connections.send(w, msg);
    }

    /// Tells connection `w` to open a window on detached workspace `dest`:
    /// the only place the server sends `OpenWindow`, so single window mode
    /// (ADR-0031) holds for every path. From the tray while the window used
    /// most recently is in single window mode
    /// (`Connections::single_window_target`), that window shows it in place
    /// instead and is then raised with `activation_token`; otherwise the tray
    /// opens one. For a window (or empty window) in single window mode `dest`
    /// stays detached, and it is told that what it moved out is there
    /// ([`tell_placed`](Self::tell_placed)).
    pub(super) fn open_window(
        &mut self,
        w: WindowId,
        dest: WorkspaceId,
        activation_token: Option<WireToken>,
    ) {
        if self.connections.is_tray(w)
            && let Some(target) = self.connections.single_window_target(false)
        {
            // The view goes out (coalesced) before the `Raise` queued below.
            self.show_in_place(target, dest);
            self.connections
                .send(target, ServerMsg::raise(activation_token));
            return;
        }
        if self.connections.delivery_mode(w) == Some(WindowModeView::Single) {
            self.tell_placed(w, dest, PlacedView::Moved);
            return;
        }
        self.connections.send(
            w,
            ServerMsg::OpenWindow {
                workspace: dest.into(),
            },
        );
    }

    /// Window `w` shows detached workspace `dest` in place: a window
    /// switches to it, an empty window attaches it.
    fn show_in_place(&mut self, w: WindowId, dest: WorkspaceId) {
        self.show_here(w, &AttachTo::Workspace(dest.into()), None);
    }

    /// Window `w` shows `to` (a workspace, or a new one whose tab runs
    /// `launch`) in place: a window switches to it, an empty window attaches
    /// it.
    pub(super) fn show_here(&mut self, w: WindowId, to: &AttachTo, launch: Option<&LaunchSpec>) {
        if self.connections.shows(w).is_some() {
            self.switch_workspace(w, to, launch);
        } else {
            self.attach_empty_window(w, to, launch);
        }
    }
}

#[cfg(test)]
mod move_tests;

#[cfg(test)]
mod placement_tests;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use witty_core::{Launch, Model, WindowId};
    use witty_protocol::MAX_WORKSPACES;

    use super::workspace_summaries;

    #[test]
    fn workspace_lists_identify_windows_that_could_have_git_drafts() {
        let mut m = Model::new(Vec::new());
        let (ws, _) = m
            .attach_window_to_new(WindowId::from(7), None, Launch::default())
            .expect("attached");
        assert!(!workspace_summaries(&m, &BTreeMap::new()).0[0].has_git);
        let _ = m.open_git(ws, witty_core::GitTab::new(None, None), false);
        assert!(workspace_summaries(&m, &BTreeMap::new()).0[0].has_git);
    }

    #[test]
    fn a_workspace_list_over_the_cap_is_cut() {
        let mut m = Model::new(Vec::new());
        for w in 1..=MAX_WORKSPACES {
            let _ = m.attach_window_to_new(WindowId::from(w as u64), None, Launch::default());
        }
        let (at, cut) = workspace_summaries(&m, &BTreeMap::new());
        assert!(!cut, "at the cap nothing is cut");
        assert_eq!(at.len(), MAX_WORKSPACES);
        // One over: the list stops at the cap, in id order.
        let over = WindowId::from(MAX_WORKSPACES as u64 + 1);
        let (late, _) = m
            .attach_window_to_new(over, None, Launch::default())
            .expect("attached");
        let (list, cut) = workspace_summaries(&m, &BTreeMap::new());
        assert!(cut);
        assert_eq!(list, at);
        assert!(list.iter().all(|s| s.id != late.into()));
    }
}
