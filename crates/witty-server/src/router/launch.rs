//! Launches and command tracking: profile launches from clients, how a
//! launch's command runs (what a new terminal runs is `terminals/shells.rs`), shell
//! marks turned into command events (a prompt readies a pending re-run,
//! `rerun.rs`), and the notice for a launched command that fails at once.

use std::time::Instant;

use witty_core::{
    CommandEvent, ContextFolder, Effect, Launch, ShellMark, StatusInput, TerminalContext,
    TerminalId, WindowId, WorkspaceId,
};
use witty_protocol::{LaunchCwd, LaunchPlace, LaunchSpec, ServerMsg};
use witty_term::ports::PtyError;

use super::Router;
use super::rerun::RerunStep;
use super::terminals::StartFolder;
use super::workspaces::PendingWhat;

/// The model's launch for a client's resolved profile ([`Launch::from`]). The folder is chosen separately
/// ([`Router::launch_cwd`]). An agent id core rejects leaves the launch with no agent; that is logged here.
pub(super) fn model_launch(spec: &LaunchSpec) -> Launch {
    let launch = Launch::from(spec);
    if let (Some(agent), None) = (&spec.agent, &launch.agent) {
        // No terminal exists yet and the window is not in hand: the profile names the launch. It is client text,
        // so it is capped (as a title is) before it is logged, and the agent id (capped on the wire) is escaped.
        tracing::debug!(
            profile = %witty_protocol::WireName::cut(spec.profile.as_str()),
            agent = %agent.as_str().escape_debug(),
            "launch names an invalid agent id; no launch plan"
        );
    }
    launch
}

/// The folder a launch on `Attach` names: only a path. `FromTerminal` is
/// ignored there (`NewWorkspace.cwd_from` says the folder) and `Default`
/// leaves the choice to it.
pub(super) fn path_of(spec: &LaunchSpec) -> Option<String> {
    match &spec.cwd {
        LaunchCwd::Path(p) => Some(p.as_str().to_owned()),
        LaunchCwd::Default | LaunchCwd::FromTerminal(_) => None,
    }
}

impl Router {
    /// Starts terminal `id`: `launch.command` if it has one, else the shell
    /// with a fresh integration nonce, the profile's environment and then
    /// the terminal's own variables ([`terminal_env`](Self::terminal_env)).
    /// If the shell cannot be started, the fallback shells are tried in
    /// order; the first that starts becomes the shell until the next
    /// settings reload, and every window is told with a notice naming the
    /// `shell` setting (see `Router::spawn_shell`), one attaching now in
    /// its attach notice, or with none open the first that attaches
    /// (`Connections::tell_of_fallback_shell`).
    /// Whether it may start outside `cwd` is the model's answer
    /// ([`Model::must_start_in_its_folder`](witty_core::Model::must_start_in_its_folder)).
    pub(super) fn spawn(
        &mut self,
        id: TerminalId,
        cwd: Option<&str>,
        launch: &Launch,
    ) -> Result<(), PtyError> {
        let folder = if self.model.must_start_in_its_folder(id) {
            StartFolder::Required
        } else {
            StartFolder::OrHome
        };
        if !launch.command.is_empty() {
            return self.spawn_command(id, cwd, folder, launch);
        }
        let nonce = witty_platform::random_nonce()
            .inspect_err(|e| tracing::warn!(error = %e, "no integration nonce"))
            .ok();
        let mut env = launch.env.clone();
        self.terminal_env(id, &mut env);
        let fell_back = self.spawn_shell(
            id,
            cwd,
            folder,
            &env,
            launch.shell_integration,
            nonce.as_deref(),
        )?;
        if let Some(text) = fell_back {
            self.connections.tell_of_fallback_shell(text);
        }
        self.arm(id, nonce);
        Ok(())
    }

    /// Takes over terminal `id`, whose program a crashed server left with the
    /// keeper (ADR-0037, fallback step 3): its screen starts blank, its
    /// program is asked to redraw, and nothing is typed into it. If it cannot
    /// be taken over it is closed in the keeper (see `Terminals::adopt`), and
    /// the caller ends it in the model.
    pub(super) fn adopt(&mut self, id: TerminalId) -> Result<(), PtyError> {
        self.terminals.adopt(id, self.now.at)?;
        if let Some(colors) = self.colors_for(id) {
            let _ = self.guarded_term(id, "set adopted terminal colors", |io| {
                io.set_colors(colors);
            });
        }
        Ok(())
    }

    /// `ClientMsg::Launch` from client `w` (showing `ws`): a new tab (with
    /// auto workspace per repo on, placed by its folder's repo), or a split
    /// of a terminal `w` owns.
    pub(super) fn launch(
        &mut self,
        w: WindowId,
        ws: WorkspaceId,
        spec: &LaunchSpec,
        place: &LaunchPlace,
    ) -> Vec<Effect> {
        let folder = self.launch_cwd(&spec.cwd).or_else(|| {
            let directory = self.model.workspace(ws)?.directory.clone();
            directory
                .or_else(|| match (place, &spec.cwd) {
                    (LaunchPlace::NewTab, LaunchCwd::Default) => self.git_worktree(w, ws),
                    _ => None,
                })
                .map(ContextFolder::as_given)
        });
        let launch = model_launch(spec);
        if matches!(place, LaunchPlace::NewTab) && self.places_by_folder(w) {
            let known = self.known_context(&spec.cwd, folder.as_ref());
            self.request_tab(w, ws, folder, PendingWhat::Launch(launch), known);
            return Vec::new();
        }
        let cwd = folder.map(|f| f.logical);
        match place {
            LaunchPlace::NewTab => self.model.new_tab_with(ws, cwd, launch),
            LaunchPlace::Split { term, dir } => {
                let t = (*term).into();
                if self.owned(w, t).is_none() {
                    return Vec::new();
                }
                self.model.split_with(ws, t, (*dir).into(), cwd, launch)
            }
        }
    }

    /// The folder of a new workspace's first tab (`AttachTo::NewWorkspace`,
    /// on `Attach` or `SwitchWorkspace`): the profile's path, else like New
    /// Tab, `cwd_from`'s folder (any terminal's folder may be read, even
    /// another window's).
    pub(super) fn new_workspace_cwd(
        &self,
        launch: Option<&LaunchSpec>,
        cwd_from: Option<witty_protocol::TerminalId>,
    ) -> Option<String> {
        launch
            .and_then(path_of)
            .or_else(|| cwd_from.and_then(|t| self.known_cwd(t.into())))
    }

    /// Shows a new workspace in `w` for `AttachTo::NewWorkspace` (`create`
    /// asks the model for it), then names it `name` as a rename would
    /// (trimmed and cut; blank or `None` keeps the generated name), in the
    /// same step: no view goes out with the generated name. The model's
    /// answer, with the rename's effects added.
    pub(super) fn new_named_workspace(
        &mut self,
        name: Option<&str>,
        create: impl FnOnce(&mut witty_core::Model) -> Option<(WorkspaceId, Vec<Effect>)>,
    ) -> Option<(WorkspaceId, Vec<Effect>)> {
        let (ws, mut fx) = create(&mut self.model)?;
        if let Some(name) = name {
            for e in self.model.rename_workspace(ws, name.to_owned()) {
                if !fx.contains(&e) {
                    fx.push(e);
                }
            }
        }
        Some((ws, fx))
    }

    /// The context a launch's folder is known to have: that of the terminal
    /// it takes its folder from, when that context answers `folder`, the one
    /// the terminal is in now ([`launch_cwd`](Self::launch_cwd)). When it
    /// does not, the terminal is asked about too, so the next launch from it
    /// need not wait.
    fn known_context(
        &mut self,
        from: &LaunchCwd,
        folder: Option<&ContextFolder>,
    ) -> Option<TerminalContext> {
        let LaunchCwd::FromTerminal(src) = from else {
            return None;
        };
        let src = (*src).into();
        let folder = folder?;
        if !self.context.is_current(src, folder) {
            // Asks nothing when its answer is on its way.
            self.context.locate(src, folder.clone());
            return None;
        }
        self.model.terminal(src).and_then(|i| i.context.clone())
    }

    /// The folder a launch starts in: another terminal's (any window's;
    /// only its folder is read), a path the client resolved, or the default.
    fn launch_cwd(&self, cwd: &LaunchCwd) -> Option<ContextFolder> {
        match cwd {
            LaunchCwd::FromTerminal(t) => self.folder_of((*t).into()),
            LaunchCwd::Path(p) => Some(ContextFolder::as_given(p.as_str().to_owned())),
            LaunchCwd::Default => None,
        }
    }

    /// Starts `launch.command` for terminal `id`, through the user's shell
    /// as a login shell (so its `PATH` applies), with no integration. The
    /// command first gets the launch plan of the agent the launch names
    /// ([`agent_launch`](Self::agent_launch)), before the wrap; the
    /// environment is the profile's, then the plan's, then the terminal's own
    /// variables. Remembered for the quick-exit notice, and as a program in
    /// the foreground for its status and busy flag whatever its pid.
    pub(super) fn spawn_command(
        &mut self,
        id: TerminalId,
        cwd: Option<&str>,
        folder: StartFolder,
        launch: &Launch,
    ) -> Result<(), PtyError> {
        let mut argv = launch.command.clone();
        let mut env = launch.env.clone();
        self.agent_launch(id, launch.agent.as_ref(), &mut argv, &mut env);
        self.terminal_env(id, &mut env);
        let command = launch.command.join(" ");
        let label = match &launch.profile {
            Some(p) => format!("`{command}` (profile {p})"),
            None => format!("`{command}`"),
        };
        self.start_command(id, cwd, folder, &argv, env, (self.now.at, label))?;
        self.status.mark_command(id);
        Ok(())
    }

    /// Arms terminal `id`'s command tracking with the nonce its shell got.
    pub(super) fn arm(&mut self, id: TerminalId, nonce: Option<String>) {
        if let Some(n) = nonce {
            self.model.arm_shell_integration(id, n);
        }
    }

    /// A shell mark from terminal `t`'s output, through the model to
    /// [`on_command_event`](Self::on_command_event). True when `t`'s status,
    /// message or title changed: the caller publishes it, paced as the rest
    /// of the terminal's events (`paced_refresh`).
    pub(super) fn shell_mark(&mut self, t: TerminalId, mark: ShellMark) -> bool {
        let mut events = Vec::new();
        self.model.shell_mark(t, mark, &mut events);
        let mut changed = false;
        for ev in &events {
            changed |= self.on_command_event(t, ev);
        }
        changed
    }

    /// The single place command events land. Every event feeds `t`'s status
    /// (trusted or not: a status only labels, it never runs anything), which
    /// the caller publishes (true when it changed); a prompt follows the
    /// terminal's folder or asks for its context again
    /// ([`follow_prompt`](Self::follow_prompt): a command may have changed
    /// folder or switched branches) and readies a pending re-run, at once. It
    /// also tells that a recognised program such as ssh has left.
    pub(super) fn on_command_event(&mut self, t: TerminalId, ev: &CommandEvent) -> bool {
        let left = self.mark_ends_program(t, ev);
        let at_prompt = matches!(ev, CommandEvent::Prompt);
        // The status ignores a prompt mark while it knows of a program's own prompt, so that goes first.
        let mut changed = left && at_prompt && self.program_left(t, self.front_pid(t));
        changed |= self
            .status
            .apply(t, StatusInput::Command(ev.clone()), self.now.at);
        // The exit status is judged by the program that gave it, so here that goes last.
        changed |= left && !at_prompt && self.program_left(t, self.front_pid(t));
        let CommandEvent::Prompt = ev else {
            return changed;
        };
        self.follow_prompt(t);
        let Some(step) = self.terminals.rerun_prompt(t, self.now.at) else {
            return changed;
        };
        match step {
            RerunStep::Drop => self.drop_rerun(t),
            _ => self.service_reruns(),
        }
        changed
    }

    /// Terminal `t` ended with `code`: a launched command that failed right
    /// after starting is reported to the window holding it, which keeps a
    /// shell if `t` was its workspace's last tab terminal; any pending
    /// re-run is dropped. Call before the model forgets `t`. `ended` is when
    /// it exited. True when it is such a command: its start failed.
    #[must_use = "a failed start keeps the session it came from"]
    pub(super) fn terminal_ended(
        &mut self,
        t: TerminalId,
        code: Option<i32>,
        ended: Instant,
    ) -> bool {
        self.terminals.take_rerun(t);
        self.links.forget(t);
        self.untrack_status(t);
        self.agent_terminal_gone(t);
        let Some((at, label)) = self.terminals.take_started(t) else {
            return false;
        };
        if code == Some(0) || ended.saturating_duration_since(at) >= self.intervals.quick_exit {
            return false;
        }
        let status = code.map_or_else(
            || "unknown (killed by a signal)".to_owned(),
            |c| c.to_string(),
        );
        let text = format!(
            "{label} exited with status {status} right after starting. \
             Check its command in config.toml."
        );
        self.notify_holder(t, text);
        self.keep_workspace_open(t);
        true
    }

    /// When `t` is alone in the last tab of the workspace a window shows,
    /// opens a shell tab in `t`'s folder first, so ending `t`
    /// does not retire the workspace, which would close the window that was
    /// just told why (a window in switcher or single window mode would be
    /// switched to another workspace instead).
    fn keep_workspace_open(&mut self, t: TerminalId) {
        let Some(ws) = self
            .connections
            .holder_of(t)
            .and_then(|w| self.connections.workspace_of(w))
            .filter(|ws| {
                self.model.workspace(*ws).is_some_and(
                    |wk| matches!(wk.tabs.as_slice(), [only] if only.terminals() == [t]),
                )
            })
        else {
            return;
        };
        // Its folder as the shell reported it, else as last observed (the
        // process has ended, so the OS has none to report now).
        let cwd = self.known_cwd(t);
        let fx = self.model.new_tab(ws, cwd);
        self.apply(fx);
    }

    /// Terminal `t` is being closed on purpose: nothing about it is
    /// reported later.
    pub(super) fn forget_terminal(&mut self, t: TerminalId) {
        self.terminals.take_rerun(t);
        self.links.forget(t);
        self.untrack_status(t);
        self.agent_terminal_gone(t);
        self.terminals.take_started(t);
    }

    /// Sends a notice to the window whose workspace holds terminal `t`
    /// (each window is its own client process), through
    /// [`send`](Self::send) so a client over its queue budget is dropped.
    pub(super) fn notify_holder(&mut self, t: TerminalId, text: String) {
        if let Some(w) = self.connections.holder_of(t) {
            self.connections.send(w, ServerMsg::notice(text));
        }
    }
}

#[cfg(test)]
mod tests {
    use witty_protocol::{LaunchSpec, WireText};

    use super::model_launch;
    use crate::router::test_support::capture_logs;

    #[test]
    fn an_invalid_agent_id_is_logged_escaped() {
        let spec = LaunchSpec {
            agent: Some(WireText::cut("Bad\u{1b}[31m")),
            ..Default::default()
        };
        let mut launch = None;
        let log = capture_logs(|| launch = Some(model_launch(&spec)));
        assert_eq!(launch.map(|l| l.agent), Some(None), "{log}");
        assert!(log.contains(r"Bad\u{1b}[31m"), "{log}");
        assert!(!log.contains('\u{1b}'), "{log:?}");
    }
}
