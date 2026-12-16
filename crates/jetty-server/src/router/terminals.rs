//! Every terminal the router holds, and what it keeps per terminal: the
//! handles and the spawner that starts them, the sink their readers report
//! to (damage routing, output counters and pending events), the emulator and
//! shell settings, launched commands' start times, pending re-runs and the
//! terminals stopped after a panic.
//!
//! Every terminal started is registered with the keeper (ADR-0037), and every
//! terminal held, started or taken over from the keeper after a crash
//! ([`adopt`](Terminals::adopt)), is closed in it exactly once whichever way it
//! ends, before any kill: a kill
//! ([`kill`](Terminals::kill)), a stop after a panic
//! ([`stop`](Terminals::stop)), ending them all at exit
//! ([`kill_all`](Terminals::kill_all)), or the program's own exit
//! ([`ended`](Terminals::ended)). A program whose master the keeper still
//! holds never gets its hangup.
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
use jetty_core::{TerminalId, WindowId};
use jetty_pty::IntegrationDir;
use jetty_term::TermEvent;
use jetty_term::ports::{
    AdoptSpec, EmulatorSettings, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

use super::panics::{contained, panic_text};
use super::rerun::PendingInput;
use super::{Moment, Router, RouterMsg};
use crate::damage::{DamageMap, PendingEvents, ServerSink};
use crate::output_activity::OutputActivity;
use crate::term_op::{OpTurn, TermAct, TermOp};
use crate::{EndedOrphan, Orphan, TakenOrphans, TerminalKeeper};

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

/// What a start does when it fails in the folder it names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StartFolder {
    /// It fails: the terminal starts in that folder or not at all.
    Required,
    /// It is tried once more in the home folder.
    OrHome,
}

/// How a terminal the router starts holding stands with the keeper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Keeping {
    /// Just started: the keeper is given copies of its master and pidfd.
    Register,
    /// Taken over from the keeper: it already holds this terminal, and
    /// `take_orphans` made it this server's, so it is not registered again.
    /// It is closed in the keeper when it ends, as every terminal held is.
    TakenOver,
}

/// A terminal the router holds.
struct HeldTerm {
    /// Shared, so an op can hold a `Weak` one; `leave_to_keeper` says why that is safe.
    io: Arc<dyn TerminalIo>,
    /// Which window's ops may run on it.
    turn: Arc<OpTurn>,
}

impl HeldTerm {
    /// A terminal no window has yet.
    fn new(io: Box<dyn TerminalIo>) -> Self {
        Self {
            io: Arc::from(io),
            turn: Arc::default(),
        }
    }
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
            shells,
            started: HashMap::new(),
            reruns: HashMap::new(),
            stopped: HashSet::new(),
            orphans: HashMap::new(),
            built: HashMap::new(),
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

    /// The integration scripts installed after the start (an upgrade's new server installs them once it holds the
    /// server): new shells load them from `dir`.
    pub(super) fn set_integration_dir(&mut self, dir: Option<IntegrationDir>) {
        self.shells.set_integration_dir(dir);
    }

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
        let spec = self
            .shells
            .shell_spec(self.shells.shell(), cwd, env, integration, nonce);
        let first = match self.spawn_with(id, spec, folder) {
            Ok(handle) => {
                self.hold(id, handle, Keeping::Register);
                return Ok(None);
            }
            // Only a required folder gives this error here: otherwise the last try named no folder.
            Err(e @ PtyError::NotAFolder { .. }) => return Err(e),
            Err(e) => e,
        };
        while let Some(shell) = self.shells.next_fallback() {
            let spec = self.shells.shell_spec(&shell, cwd, env, integration, nonce);
            match self.spawn_with(id, spec, folder) {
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
                    self.hold(id, handle, Keeping::Register);
                    return Ok(Some(text));
                }
                Err(e) => tracing::debug!(shell = ?shell, error = %e, "fallback shell failed"),
            }
        }
        Err(first)
    }

    /// Starts `argv` for terminal `id` in `cwd`, or elsewhere if `folder`
    /// allows it, with `env`, through the shell as a login shell, remembering
    /// that it started at `now` and that a notice names it `label`.
    pub(super) fn spawn_command(
        &mut self,
        id: TerminalId,
        cwd: Option<&str>,
        folder: StartFolder,
        argv: &[String],
        env: Vec<(String, String)>,
        (now, label): (Instant, String),
    ) -> Result<(), PtyError> {
        let spec = self.shells.command_spec(argv, cwd, env);
        let handle = self.spawn_with(id, spec, folder)?;
        self.hold(id, handle, Keeping::Register);
        self.started.insert(id, (now, label));
        Ok(())
    }

    /// Takes the terminals a crashed server left from the keeper (the one
    /// call that waits on it, bounded, made once as the router starts, before
    /// any window is served) and keeps them until each is taken over or
    /// closed. How many were taken, the terminals the keeper reported ended
    /// during the restart, and whether the keeper's list was whole.
    pub(super) fn take_orphans(&mut self) -> (usize, Vec<EndedOrphan>, bool) {
        let TakenOrphans {
            orphans,
            ended,
            whole,
        } = self.keeper.take_orphans();
        for orphan in orphans {
            if let Some(twice) = self.orphans.insert(orphan.id, orphan) {
                // The copies of the first go with it; the keeper holds one terminal per id.
                tracing::warn!(
                    terminal = twice.id.get(),
                    "the keeper handed over one terminal twice"
                );
            }
        }
        (self.orphans.len(), ended, whole)
    }

    /// The orphans waiting to be taken over, in id order.
    pub(super) fn orphan_ids(&self) -> Vec<TerminalId> {
        let mut ids: Vec<TerminalId> = self.orphans.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// Takes over terminal `id`: one an upgrade built
    /// ([`build_taken`](Self::build_taken)), now placed, or an orphan from
    /// [`take_orphans`](Self::take_orphans), which runs from now on as a
    /// terminal started here does, its emulator blank at its PTY's size with
    /// the current emulator settings. If an orphan cannot be taken over, it
    /// is closed in the keeper, so its program gets its hangup instead of
    /// running unseen.
    pub(super) fn adopt(&mut self, id: TerminalId, now: Instant) -> Result<(), PtyError> {
        if let Some(handle) = self.built.remove(&id) {
            self.hold(id, handle, Keeping::TakenOver);
            return Ok(());
        }
        let Some(Orphan {
            pid,
            master,
            pidfd,
            exit,
            ..
        }) = self.orphans.remove(&id)
        else {
            return Err(PtyError::Pty {
                id,
                op: "take over a terminal",
                message: "the keeper handed over no such terminal".to_owned(),
            });
        };
        let emulator = self.shells.emulator();
        let spec = AdoptSpec {
            master,
            pidfd,
            pid,
            scrollback: emulator.scrollback,
            kitty_keyboard: emulator.kitty_keyboard,
            exit,
            paused: false,
            screen: None,
            now,
        };
        match self.spawner.adopt(id, spec, Arc::clone(&self.sink)) {
            Ok(handle) => {
                self.hold(id, handle, Keeping::TakenOver);
                Ok(())
            }
            Err(e) => {
                self.keeper.close(id);
                Err(e)
            }
        }
    }

    /// An upgrade's new server builds the terminals the keeper handed over
    /// (`terminals`), each paused with its screen from `screens` (blank
    /// without one, its program then asked to redraw), with the current
    /// emulator settings. They wait for the layout to place them
    /// ([`adopt`](Self::adopt)). Their ids, in order; `Err` names the first
    /// that could not be built. A handle built is never dropped before the
    /// older server let go: dropping it hangs its program up.
    pub(super) fn build_taken(
        &mut self,
        terminals: Vec<Orphan>,
        mut screens: std::collections::BTreeMap<TerminalId, Vec<u8>>,
        now: Instant,
    ) -> Result<Vec<TerminalId>, String> {
        let emulator = self.shells.emulator();
        for Orphan {
            id,
            pid,
            master,
            pidfd,
            exit,
        } in terminals
        {
            let spec = AdoptSpec {
                master,
                pidfd,
                pid,
                scrollback: emulator.scrollback,
                kitty_keyboard: emulator.kitty_keyboard,
                exit,
                paused: true,
                screen: screens.remove(&id),
                now,
            };
            let handle = self
                .spawner
                .adopt(id, spec, Arc::clone(&self.sink))
                .map_err(|e| format!("terminal {} could not be taken over ({e})", id.get()))?;
            if let Some(twice) = self.built.insert(id, handle) {
                // Invariant: the process ends without dropping it (see the docs above).
                std::mem::forget(twice);
                return Err(format!(
                    "the keeper handed over terminal {} twice",
                    id.get()
                ));
            }
        }
        let mut ids: Vec<TerminalId> = self.built.keys().copied().collect();
        ids.sort_unstable();
        Ok(ids)
    }

    /// The terminals built for an upgrade ([`build_taken`](Self::build_taken))
    /// that no layout placed, in id order.
    pub(super) fn unplaced(&self) -> Vec<TerminalId> {
        let mut ids: Vec<TerminalId> = self.built.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// The keeper.
    pub(super) fn keeper(&self) -> Arc<dyn TerminalKeeper> {
        Arc::clone(&self.keeper)
    }

    /// Closes in the keeper every orphan not taken over (one the model did
    /// not place: an id already live), so no program runs unseen.
    pub(super) fn close_orphans_left(&mut self) {
        for (id, _orphan) in self.orphans.drain() {
            tracing::warn!(
                terminal = id.get(),
                "a terminal the keeper handed over was not taken over; closed it"
            );
            self.keeper.close(id);
        }
    }

    /// Keeps `orphan`, which the keeper handed over after [`take_orphans`](Self::take_orphans) returned, until it is
    /// taken over ([`adopt`](Self::adopt)).
    pub(super) fn keep_late_orphan(&mut self, orphan: Orphan) {
        if let Some(twice) = self.orphans.insert(orphan.id, orphan) {
            // The copies of the first go with it; the keeper holds one terminal per id.
            tracing::warn!(
                terminal = twice.id.get(),
                "the keeper handed over one terminal twice"
            );
        }
    }

    /// Lets `orphan` go, never taken over: this server's copies of it are dropped and the keeper closes its own, so
    /// its program gets its hangup instead of running unseen.
    pub(super) fn close_orphan(&self, orphan: Orphan) {
        let id = orphan.id;
        drop(orphan);
        self.keeper.close(id);
    }

    /// Holds terminal `id`, from now on closed in the keeper whichever way it
    /// ends. A terminal just started is registered with the keeper first
    /// ([`Keeping`]); one whose copies cannot be had (a scripted one, or no
    /// descriptors left) is not registered, and works all the same.
    fn hold(&mut self, id: TerminalId, handle: Box<dyn TerminalIo>, keeping: Keeping) {
        if keeping == Keeping::Register {
            match handle.keeper_fds() {
                Ok(fds) => self.keeper.register(id, handle.shell_pid(), fds),
                Err(e) => {
                    tracing::debug!(terminal = id.get(), error = %e, "the keeper does not hold this terminal");
                }
            }
        }
        self.terms.insert(id, HeldTerm::new(handle));
    }

    /// Starts `spec` for terminal `id`; if that fails in a folder that is not
    /// [required](StartFolder::Required) (it is gone, say), starts it with no
    /// folder instead, which is the home folder.
    fn spawn_with(
        &self,
        id: TerminalId,
        spec: SpawnSpec,
        folder: StartFolder,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        let may_retry = folder == StartFolder::OrHome && spec.cwd.is_some();
        let retry = may_retry.then(|| SpawnSpec {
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

    /// Closes terminal `t` in the keeper (unless a stop after a panic
    /// already did), kills it and lets go of its handle; its reader then
    /// reports the exit.
    pub(super) fn kill(&mut self, t: TerminalId) {
        if let Some(h) = self.terms.remove(&t) {
            if !self.stopped.contains(&t) {
                self.keeper.close(t);
            }
            h.io.kill();
        }
    }

    /// Closes every terminal in the keeper (but those a stop after a panic
    /// already closed), kills it and drops its handle. Sessions may share a
    /// handle, so dropping this copy need not be the last: every process is
    /// ended explicitly. Each close and kill is contained on its own: it
    /// touches only its own handle, so a panic in one still kills the rest.
    /// `false` if one panicked.
    pub(super) fn kill_all(&mut self) -> bool {
        let mut clean = true;
        for (t, h) in &self.terms {
            clean &= contained("killing a terminal", || {
                if !self.stopped.contains(t) {
                    self.keeper.close(*t);
                }
                h.io.kill();
            })
            .is_some();
        }
        // Every handle was told to end; a panic in a drop leaves the rest
        // to the server's exit.
        clean &= contained("dropping the terminals", || self.terms.clear()).is_some();
        clean
    }

    /// Whether the keeper keeps the terminals registered with it now
    /// ([`TerminalKeeper::keeps`]).
    pub(super) fn keeps(&self) -> bool {
        self.keeper.keeps()
    }

    /// Leaves every terminal to the keeper as a crash would, for a server
    /// that exits at once: none is closed in the keeper or killed, and no
    /// handle is dropped, since dropping one kills its program. The handles
    /// are leaked (`mem::forget`), which is safe as the process ends next:
    /// its exit closes this server's copies of each PTY, the keeper's copies
    /// keep the programs running, and the server it starts takes them over.
    /// The orphans not yet taken over are dropped: the keeper still holds
    /// them. A handle is an `Arc`, and forgetting the router's copy leaves its count at one or more for good:
    /// a `Weak` upgraded elsewhere only adds a copy and drops back to that one, so no copy is ever the last
    /// and no handle's drop kills its program. How many terminals were left.
    pub(super) fn leave_to_keeper(&mut self) -> usize {
        let left = self.terms.len();
        for (_, held) in self.terms.drain() {
            // Invariant: the process exits next (see above); a handle's drop would kill its program.
            std::mem::forget(held.io);
        }
        self.stopped.clear();
        self.orphans.clear();
        left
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

    /// The op that does `act` to terminal `t` for window `w`, for `w`'s
    /// session to run (`crate::term_op`). Building it takes no terminal's
    /// lock; a panic in it is contained as in [`guarded`](Self::guarded).
    pub(super) fn op(&mut self, t: TerminalId, w: WindowId, act: TermAct) -> Called<TermOp> {
        let Some(HeldTerm { io, turn }) = self.terms.get(&t) else {
            return Called::Gone;
        };
        let (handle, turn) = (Arc::downgrade(io), Arc::clone(turn));
        let damage = Arc::clone(&self.damage);
        self.guarded(t, act.what(), |h| {
            TermOp::new(t, w, act, h.shared().clone(), handle, turn, damage)
        })
    }

    /// Window `w` has terminal `t` from now on ([`OpTurn::held_by`]).
    pub(super) fn held_by(&self, t: TerminalId, w: WindowId) {
        if let Some(h) = self.terms.get(&t) {
            h.turn.held_by(w);
        }
    }

    /// Every terminal's ops wait from now on ([`OpTurn::pause`]).
    pub(super) fn pause_ops(&self) {
        for h in self.terms.values() {
            h.turn.pause();
        }
    }

    /// Every terminal's ops may run again ([`OpTurn::resume`]). Those of one let go meanwhile need no resume: they are
    /// skipped, for want of its handle, before they ask.
    pub(super) fn resume_ops(&self) {
        for h in self.terms.values() {
            h.turn.resume();
        }
    }

    /// Stops terminal `t` after a panic in `what`: logs it at `error`,
    /// closes it in the keeper (the first time), kills it (its reader then
    /// reports the exit as usual) and drops its later events until that exit.
    /// `true` the first time `t` is stopped.
    #[must_use = "the stopped notice is the router's job"]
    pub(super) fn stop(&mut self, t: TerminalId, what: &'static str, panic: &str) -> bool {
        tracing::error!(
            terminal = t.get(),
            what,
            panic,
            "a terminal panicked; stopping it"
        );
        let first = self.stopped.insert(t);
        if let Some(h) = self.terms.get(&t) {
            if first {
                self.keeper.close(t);
            }
            h.io.kill();
        }
        first
    }

    /// Whether `t` was stopped after a panic and has not exited yet.
    pub(super) fn is_stopped(&self, t: TerminalId) -> bool {
        self.stopped.contains(&t)
    }

    /// Terminal `t`'s process ended: its handle is dropped and it is no
    /// longer stopped. A program that exited by itself is closed in the
    /// keeper now; a terminal killed or stopped was closed then.
    pub(super) fn ended(&mut self, t: TerminalId) {
        let held = self.terms.remove(&t).is_some();
        let stopped = self.stopped.remove(&t);
        if held && !stopped {
            self.keeper.close(t);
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
