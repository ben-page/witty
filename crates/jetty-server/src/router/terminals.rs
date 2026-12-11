//! Every terminal the router holds, and what it keeps per terminal: the
//! handles and the spawner that starts them, the sink their readers report
//! to (damage routing, output counters and pending events), the emulator and
//! shell settings, launched commands' start times, pending re-runs and the
//! terminals stopped after a panic.
//!
//! A call into a terminal's handle that may run its emulator goes through
//! [`guarded`](Terminals::guarded): a panic in it stops that terminal (see
//! `panics`) instead of ending the router. The router decides who may reach
//! a terminal; this only holds them.

use std::collections::{HashMap, HashSet};
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::time::Instant;

use crossbeam_channel::Sender;
use jetty_core::TerminalId;
use jetty_term::TermEvent;
use jetty_term::ports::{
    EmulatorSettings, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

use super::panics::{contained, panic_text};
use super::rerun::PendingInput;
use super::{Router, RouterMsg};
use crate::damage::{DamageMap, PendingEvents, ServerSink};
use crate::output_activity::OutputActivity;

mod output;
mod reruns;
mod shells;
#[cfg(test)]
mod tests;

pub(super) use shells::Shells;

/// What a [guarded](Terminals::guarded) call came to.
#[must_use = "a stopped terminal's notice is the router's job"]
pub(super) enum Called<R> {
    /// The call returned.
    Returned(R),
    /// No such terminal: nothing was called.
    Gone,
    /// The call panicked and the terminal is stopped; `first` when it was
    /// not stopped before, so every window is told.
    Stopped { first: bool },
}

/// Every terminal the router holds, and what it keeps per terminal.
pub(super) struct Terminals {
    terms: HashMap<TerminalId, Box<dyn TerminalIo>>,
    spawner: Arc<dyn TerminalSpawner>,
    /// What every terminal's reader reports to: `damage`, `activity` and
    /// `pending`, and exits to the router.
    sink: Arc<dyn TerminalSink>,
    damage: Arc<DamageMap>,
    /// Each terminal's events not yet applied, shared with the sink.
    pending: Arc<PendingEvents>,
    /// A taken slot's events while they are applied, kept for its capacity.
    taken: Vec<TermEvent>,
    /// Output counters the readers bump, sampled by the status poll.
    activity: Arc<OutputActivity>,
    shells: Shells,
    /// Launched commands (not shells): when they started and how a notice
    /// names them, for the notice when one fails at once.
    started: HashMap<TerminalId, (Instant, String)>,
    /// Commands to type at a reopened shell's first prompt.
    reruns: HashMap<TerminalId, PendingInput>,
    /// Terminals stopped after a panic: their events are dropped until they
    /// exit (see `panics`).
    stopped: HashSet<TerminalId>,
}

impl Terminals {
    /// No terminals yet; their readers will report to `router`.
    pub(super) fn new(
        spawner: Arc<dyn TerminalSpawner>,
        shells: Shells,
        router: Sender<RouterMsg>,
    ) -> Self {
        let damage = Arc::new(DamageMap::default());
        let activity = Arc::new(OutputActivity::default());
        let pending = Arc::new(PendingEvents::default());
        let sink = Arc::new(ServerSink::new(
            Arc::clone(&damage),
            Arc::clone(&activity),
            Arc::clone(&pending),
            router,
        ));
        Self {
            terms: HashMap::new(),
            spawner,
            sink,
            damage,
            pending,
            taken: Vec::new(),
            activity,
            shells,
            started: HashMap::new(),
            reruns: HashMap::new(),
            stopped: HashSet::new(),
        }
    }

    /// The settings changed: new terminals start with these.
    pub(super) fn set_shells(
        &mut self,
        shell: Vec<String>,
        fallback: Vec<Vec<String>>,
        emulator: EmulatorSettings,
        integration: bool,
    ) {
        self.shells.set(shell, fallback, emulator, integration);
    }

    /// Starts terminal `id`'s shell in `cwd` with `env` (see
    /// [`Shells::shell_spec`]). If the shell cannot be started, the fallback
    /// shells are tried in order; the first that starts becomes the shell
    /// until the next settings change, and the notice every window gets,
    /// naming the `shell` setting, is returned.
    pub(super) fn spawn_shell(
        &mut self,
        id: TerminalId,
        cwd: Option<&str>,
        env: &[(String, String)],
        integration: Option<bool>,
        nonce: Option<&str>,
    ) -> Result<Option<String>, PtyError> {
        let spec = self
            .shells
            .shell_spec(self.shells.shell(), cwd, env, integration, nonce);
        let first = match self.spawn_with(id, spec) {
            Ok(handle) => {
                self.terms.insert(id, handle);
                return Ok(None);
            }
            Err(e) => e,
        };
        while let Some(shell) = self.shells.next_fallback() {
            let spec = self.shells.shell_spec(&shell, cwd, env, integration, nonce);
            match self.spawn_with(id, spec) {
                Ok(handle) => {
                    let bad = self.shells.shell();
                    tracing::warn!(bad = ?bad, using = ?shell, error = %first, "shell fell back");
                    let text = format!(
                        "Could not start the shell {} ({first}); using {} instead. \
                         Check the `shell` setting in config.toml.",
                        bad.join(" "),
                        shell.join(" "),
                    );
                    self.shells.fell_back_to(shell);
                    self.terms.insert(id, handle);
                    return Ok(Some(text));
                }
                Err(e) => tracing::debug!(shell = ?shell, error = %e, "fallback shell failed"),
            }
        }
        Err(first)
    }

    /// Starts `argv` for terminal `id` in `cwd` with `env`, through the
    /// shell as a login shell, remembering that it started at `now` and that
    /// a notice names it `label`.
    pub(super) fn spawn_command(
        &mut self,
        id: TerminalId,
        cwd: Option<&str>,
        argv: &[String],
        env: Vec<(String, String)>,
        (now, label): (Instant, String),
    ) -> Result<(), PtyError> {
        let spec = self.shells.command_spec(argv, cwd, env);
        let handle = self.spawn_with(id, spec)?;
        self.terms.insert(id, handle);
        self.started.insert(id, (now, label));
        Ok(())
    }

    /// Starts `spec` for terminal `id`; if a remembered folder is gone,
    /// starts it with no folder instead, which is the home folder.
    fn spawn_with(&self, id: TerminalId, spec: SpawnSpec) -> Result<Box<dyn TerminalIo>, PtyError> {
        let retry = spec.cwd.is_some().then(|| SpawnSpec {
            cwd: None,
            ..spec.clone()
        });
        match (self.spawner.spawn(id, spec, Arc::clone(&self.sink)), retry) {
            (Err(e), Some(retry)) => {
                tracing::debug!(terminal = id.get(), error = %e, "retrying without cwd");
                self.spawner.spawn(id, retry, Arc::clone(&self.sink))
            }
            (r, _) => r,
        }
    }

    /// Kills terminal `t` and lets go of its handle; its reader then reports
    /// the exit.
    pub(super) fn kill(&mut self, t: TerminalId) {
        if let Some(h) = self.terms.remove(&t) {
            h.kill();
        }
    }

    /// Kills every terminal and drops its handle. Sessions may share a
    /// handle, so dropping this copy need not be the last: every process is
    /// ended explicitly. Each kill is contained on its own: it touches only
    /// its own handle, so a panic in one still kills the rest. `false` if
    /// one panicked.
    pub(super) fn kill_all(&mut self) -> bool {
        let mut clean = true;
        for h in self.terms.values() {
            clean &= contained("killing a terminal", || h.kill()).is_some();
        }
        // Every handle was told to end; a panic in a drop leaves the rest
        // to the server's exit.
        clean &= contained("dropping the terminals", || self.terms.clear()).is_some();
        clean
    }

    /// Runs `call` on terminal `t` with a panic in it contained: the
    /// terminal is then stopped ([`stop`](Self::stop)). The emulator lock is
    /// a `parking_lot` mutex: it unlocks on unwind and does not poison, so
    /// the state stays usable for the kill.
    pub(super) fn guarded<R>(
        &mut self,
        t: TerminalId,
        what: &'static str,
        call: impl FnOnce(&dyn TerminalIo) -> R,
    ) -> Called<R> {
        let Some(handle) = self.terms.get(&t).map(AsRef::as_ref) else {
            return Called::Gone;
        };
        match panic::catch_unwind(AssertUnwindSafe(|| call(handle))) {
            Ok(r) => Called::Returned(r),
            Err(p) => Called::Stopped {
                first: self.stop(t, what, panic_text(&*p)),
            },
        }
    }

    /// Stops terminal `t` after a panic in `what`: logs it at `error`, kills
    /// it (its reader then reports the exit as usual) and drops its later
    /// events until that exit. `true` the first time `t` is stopped.
    #[must_use = "the stopped notice is the router's job"]
    pub(super) fn stop(&mut self, t: TerminalId, what: &'static str, panic: &str) -> bool {
        tracing::error!(
            terminal = t.get(),
            what,
            panic,
            "a terminal panicked; stopping it"
        );
        if let Some(h) = self.terms.get(&t) {
            h.kill();
        }
        self.stopped.insert(t)
    }

    /// Whether `t` was stopped after a panic and has not exited yet.
    pub(super) fn is_stopped(&self, t: TerminalId) -> bool {
        self.stopped.contains(&t)
    }

    /// Terminal `t`'s process ended: its handle is dropped and it is no
    /// longer stopped.
    pub(super) fn ended(&mut self, t: TerminalId) {
        self.terms.remove(&t);
        self.stopped.remove(&t);
    }

    /// Terminal `t`'s handle, while it runs.
    pub(super) fn get(&self, t: TerminalId) -> Option<&dyn TerminalIo> {
        self.terms.get(&t).map(AsRef::as_ref)
    }

    /// Whether the router holds terminal `t`.
    pub(super) fn contains(&self, t: TerminalId) -> bool {
        self.terms.contains_key(&t)
    }

    /// Whether the router holds no terminal.
    pub(super) fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// Every terminal the router holds.
    pub(super) fn ids(&self) -> impl Iterator<Item = TerminalId> + '_ {
        self.terms.keys().copied()
    }

    /// Every terminal the router holds, with its handle.
    pub(super) fn iter(&self) -> impl Iterator<Item = (TerminalId, &dyn TerminalIo)> {
        self.terms.iter().map(|(t, h)| (*t, h.as_ref()))
    }

    /// The folder the OS reports for terminal `t`.
    pub(super) fn cwd(&self, t: TerminalId) -> Option<String> {
        self.get(t).and_then(TerminalIo::cwd)
    }

    /// Forgets when terminal `t`'s launched command started, returning that
    /// and the name its notice uses; `None` for a shell.
    pub(super) fn take_started(&mut self, t: TerminalId) -> Option<(Instant, String)> {
        self.started.remove(&t)
    }
}

#[cfg(test)]
impl Terminals {
    /// Holds `io` as terminal `t`, as a spawn would.
    pub(super) fn insert(&mut self, t: TerminalId, io: Box<dyn TerminalIo>) {
        self.terms.insert(t, io);
    }

    /// How many terminals the router holds.
    pub(super) fn len(&self) -> usize {
        self.terms.len()
    }

    /// The pending events slots, shared with the sink.
    pub(super) fn pending(&self) -> &Arc<PendingEvents> {
        &self.pending
    }

    /// The terminals stopped after a panic.
    pub(super) fn stopped_mut(&mut self) -> &mut HashSet<TerminalId> {
        &mut self.stopped
    }

    /// The pending re-runs.
    pub(super) fn reruns(&self) -> &HashMap<TerminalId, PendingInput> {
        &self.reruns
    }

    /// Whether terminal `t` runs a launched command still remembered for
    /// the quick-exit notice.
    pub(super) fn started(&self, t: TerminalId) -> bool {
        self.started.contains_key(&t)
    }
}

impl Router {
    /// Terminal `t`'s process ended with `code` and its output is drained:
    /// everything that refers to it lets go, in this order (the sessions
    /// are told once the handle is gone), then the model ends it.
    pub(super) fn terminal_exited(&mut self, t: TerminalId, code: Option<i32>) {
        // Its reader sent every events wake before its exit, so nothing is
        // left pending here.
        self.terminals.forget_events(t);
        if self.model.terminal(t).is_some() {
            self.layouts.ended_on_its_own();
        }
        self.terminals.ended(t);
        // After the handle is dropped: no later `Show` can carry `t`.
        self.connections.forget_terminal(t);
        self.forget_previews(t);
        self.context.forget(t);
        self.terminal_ended(t, code);
        let fx = self.model.terminal_exited(t, self.now.unix);
        self.apply(fx);
    }
}
