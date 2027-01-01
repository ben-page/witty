//! Every terminal the router holds, and what it keeps per terminal: the
//! handles and the spawner that starts them, the sink their readers report
//! to (damage routing, output counters and pending events), the emulator and
//! shell settings, launched commands' start times, pending re-runs and the
//! terminals stopped after a panic.
//!
//! `keeper` handles registration, recovery after a crash and the keeper's
//! part in closing or handing over terminals (ADR-0037).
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
use witty_core::TerminalId;
use witty_pty::{Injected, IntegrationDir};
use witty_term::TermEvent;
use witty_term::ports::{
    EmulatorSettings, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

use super::panics::panic_text;
use super::rerun::PendingInput;
use super::{Moment, Router, RouterMsg};
use crate::damage::{DamageMap, PendingEvents, ServerSink};
use crate::output_activity::OutputActivity;
use crate::{Orphan, TerminalKeeper};

mod keeper;
mod output;
mod reruns;
mod shells;
mod start;
pub(super) use start::Starts;
#[cfg(test)]
mod tests;
mod turn;

use keeper::Keeping;
pub(super) use shells::Shells;
use turn::HeldTerm;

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

/// What a start does when it fails in the folder it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StartFolder {
    /// It fails: the terminal starts in that folder or not at all.
    Required,
    /// It is tried once more in the home folder.
    OrHome,
}

/// Every terminal the router holds, and what it keeps per terminal.
pub(super) struct Terminals {
    terms: HashMap<TerminalId, HeldTerm>,
    spawner: Arc<dyn TerminalSpawner>,
    /// Holds a copy of every terminal's master, so its program outlives a crash.
    keeper: Arc<dyn TerminalKeeper>,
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
    pub(super) schemes: std::collections::HashMap<String, [witty_term::TerminalColors; 2]>,
    pub(super) base_colors: Option<witty_term::TerminalColors>,
    pub(super) light: Option<bool>,
    shells: Shells,
    /// Launched commands (not shells): when they started and how a notice
    /// names them, for the notice when one fails at once.
    started: HashMap<TerminalId, (Instant, String)>,
    /// Commands to type at a reopened shell's first prompt.
    reruns: HashMap<TerminalId, PendingInput>,
    /// Terminals stopped after a panic: their events are dropped until they
    /// exit (see `panics`).
    stopped: HashSet<TerminalId>,
    /// The terminals a crashed server left with the keeper, taken at start
    /// and waiting to be taken over ([`adopt`](Self::adopt)).
    orphans: HashMap<TerminalId, Orphan>,
    /// The terminals an upgrade's new server built from what the older
    /// server and the keeper handed over, paused with their screens, waiting
    /// for the layout to place them ([`adopt`](Self::adopt)).
    built: HashMap<TerminalId, Box<dyn TerminalIo>>,
}

impl Terminals {
    /// No terminals yet; their readers will report to `router`, and each is
    /// registered with `keeper`.
    pub(super) fn new(
        spawner: Arc<dyn TerminalSpawner>,
        keeper: Arc<dyn TerminalKeeper>,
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
            keeper,
            sink,
            damage,
            pending,
            taken: Vec::new(),
            activity,
            schemes: std::collections::HashMap::new(),
            base_colors: None,
            light: None,
            shells,
            started: HashMap::new(),
            reruns: HashMap::new(),
            stopped: HashSet::new(),
            orphans: HashMap::new(),
            built: HashMap::new(),
        }
    }

    /// The shell the built-in Shell profile starts, including any fallback now in use.
    pub(super) fn shell_program(&self) -> Option<&str> {
        self.shells.shell().first().map(String::as_str)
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

    /// The integration scripts installed after the start (an upgrade's new server installs them once it holds the
    /// server): new shells load them from `dir`.
    pub(super) fn set_integration_dir(&mut self, dir: Option<IntegrationDir>) {
        self.shells.set_integration_dir(dir);
    }
}

impl Router {
    /// Starts terminal `id`'s shell in `cwd`, or elsewhere if `folder` allows
    /// it, with `env` (see [`Shells::shell_spec`]). If the shell cannot be
    /// started, the fallback shells are tried in order; the first that starts
    /// becomes the shell until the next settings change, and the notice for
    /// the windows, naming the `shell` setting, is returned. A missing folder
    /// that is [required](StartFolder::Required) tries no fallback shell: no
    /// shell starts there, and each one tried is used up.
    pub(super) fn spawn_shell(
        &mut self,
        id: TerminalId,
        cwd: Option<&str>,
        folder: StartFolder,
        env: &[(String, String)],
        integration: Option<bool>,
        nonce: Option<&str>,
    ) -> Result<Option<String>, PtyError> {
        self.starts.begin(self.intervals.start_wait);
        let (spec, injected) = self.terminals.shells.shell_spec(
            self.terminals.shells.shell(),
            cwd,
            env,
            integration,
            nonce,
        );
        let first = match self.spawn_with(id, spec, folder) {
            Ok(handle) => {
                self.terminals.hold(id, handle, Keeping::Register);
                self.note_injected(id, injected);
                return Ok(None);
            }
            // Only a required folder gives this error here: otherwise the last try named no folder.
            Err(e @ PtyError::NotAFolder { .. }) => return Err(e),
            Err(e) if self.starts.stopped() => return Err(e),
            Err(e) => e,
        };
        while let Some(shell) = self.terminals.shells.next_fallback() {
            let (spec, injected) =
                self.terminals
                    .shells
                    .shell_spec(&shell, cwd, env, integration, nonce);
            match self.spawn_with(id, spec, folder) {
                Ok(handle) => {
                    let bad = self.terminals.shells.shell();
                    tracing::warn!(bad = ?bad, using = ?shell, error = %first, "shell fell back");
                    let text = format!(
                        "Could not start the shell {} ({first}); using {} instead. \
                         Check the `shell` setting in config.toml.",
                        bad.join(" "),
                        shell.join(" "),
                    );
                    let shell_changed = bad.first() != shell.first();
                    self.terminals.shells.fell_back_to(shell);
                    if shell_changed {
                        self.shell_changed();
                    }
                    self.terminals.hold(id, handle, Keeping::Register);
                    self.note_injected(id, injected);
                    return Ok(Some(text));
                }
                Err(e) if self.starts.stopped() => return Err(e),
                Err(e) => tracing::debug!(shell = ?shell, error = %e, "fallback shell failed"),
            }
        }
        Err(first)
    }

    /// Tells the model if terminal `id`'s shell loads the integration script.
    fn note_injected(&mut self, id: TerminalId, injected: Injected) {
        if matches!(injected, Injected::Yes(_)) {
            self.model.shell_loads_integration(id);
        }
    }

    /// Starts `argv` for terminal `id` in `cwd`, or elsewhere if `folder`
    /// allows it, with `env`, through the shell as a login shell, remembering
    /// that it started at `now` and that a notice names it `label`.
    pub(super) fn start_command(
        &mut self,
        id: TerminalId,
        cwd: Option<&str>,
        folder: StartFolder,
        argv: &[String],
        env: Vec<(String, String)>,
        (now, label): (Instant, String),
    ) -> Result<(), PtyError> {
        self.starts.begin(self.intervals.start_wait);
        let spec = self.terminals.shells.command_spec(argv, cwd, env);
        let handle = self.spawn_with(id, spec, folder)?;
        self.terminals.hold(id, handle, Keeping::Register);
        self.terminals.started.insert(id, (now, label));
        Ok(())
    }

    /// Starts `spec` for terminal `id`; if that fails in a folder that is not
    /// [required](StartFolder::Required) (it is gone, say), starts it with no
    /// folder instead, which is the home folder.
    fn spawn_with(
        &mut self,
        id: TerminalId,
        spec: SpawnSpec,
        folder: StartFolder,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        let mut spec = spec;
        spec.emulator.colors = self.colors_for(id);
        let may_retry = folder == StartFolder::OrHome && spec.cwd.is_some();
        let retry = may_retry.then(|| SpawnSpec {
            cwd: None,
            ..spec.clone()
        });
        match (self.start_attempt(id, spec), retry) {
            (Err(e), Some(retry)) if !self.starts.stopped() => {
                tracing::debug!(terminal = id.get(), error = %e, "retrying without cwd");
                self.start_attempt(id, retry)
            }
            (r, _) => r,
        }
    }
}

impl Terminals {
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
        let Some(handle) = self.terms.get(&t).map(|h| h.io.as_ref()) else {
            return Called::Gone;
        };
        match panic::catch_unwind(AssertUnwindSafe(|| call(handle))) {
            Ok(r) => Called::Returned(r),
            Err(p) => Called::Stopped {
                first: self.stop(t, what, panic_text(&*p)),
            },
        }
    }

    /// Terminal `t`'s handle, while it runs.
    pub(super) fn get(&self, t: TerminalId) -> Option<&dyn TerminalIo> {
        self.terms.get(&t).map(|h| h.io.as_ref())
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
        self.terms.iter().map(|(t, h)| (*t, h.io.as_ref()))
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
        self.terms.insert(t, HeldTerm::new(io));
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
    /// are told once the handle is gone), then the model ends it: as a start
    /// that failed when a launched command failed right after starting
    /// ([`terminal_ended`](Self::terminal_ended)).
    pub(super) fn terminal_exited(&mut self, t: TerminalId, code: Option<i32>) {
        self.terminal_exited_at(t, code, self.now);
    }

    /// [`terminal_exited`](Self::terminal_exited) for an exit that came at
    /// `at`, an earlier turn's `now` (one held during an upgrade, see
    /// `takeover`): its quick-exit check and its Recently closed stamp go by
    /// when it ended.
    pub(super) fn terminal_exited_at(&mut self, t: TerminalId, code: Option<i32>, at: Moment) {
        // Its reader sent every events wake before its exit, so nothing is
        // left pending here.
        self.terminals.forget_events(t);
        let live = self.model.terminal(t).is_some();
        if live {
            self.layouts.ended_on_its_own();
        }
        self.terminals.ended(t);
        // After the handle is dropped: no later `Show` can carry `t`.
        self.connections.forget_terminal(t);
        self.forget_previews(t);
        // A terminal closed on purpose was forgotten at its close.
        if live {
            self.context.forget(t);
        }
        // Asked before `failed_at_start` takes the origin.
        let goes_back = self.model.goes_back_if_it_fails(t);
        let fx = if self.terminal_ended(t, code, at.at) {
            if goes_back {
                // Saved in this turn, as for a start that failed (`Router::drop_unstarted`): a crash right after
                // must not bring back both the session and its tab. Any other exit waits for the save delay.
                self.layouts.changed_now(self.now.at);
            }
            self.model.failed_at_start(t, at.unix)
        } else {
            self.model.terminal_exited(t, at.unix)
        };
        self.apply(fx);
    }
}
