//! Register a new terminal if its descriptors can be copied. A terminal taken
//! over by [`adopt`](Terminals::adopt) is already held by the keeper.
//!
//! Close a held terminal in the keeper once, before killing it, so the
//! keeper's copy of the PTY cannot prevent a hangup. This applies to
//! [`kill`](Terminals::kill), [`stop`](Terminals::stop) after a panic,
//! [`kill_all`](Terminals::kill_all) at shutdown and the program's own
//! exit ([`ended`](Terminals::ended)). A server leaving its terminals to
//! a replacement must keep those copies open instead.

use std::sync::Arc;
use std::time::Instant;

use witty_core::TerminalId;
use witty_term::ports::{AdoptSpec, PtyError, TerminalIo};

use super::{HeldTerm, Terminals};
use crate::router::panics::contained;
use crate::{EndedOrphan, Orphan, TakenOrphans, TerminalKeeper};

/// How a terminal the router starts holding stands with the keeper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keeping {
    /// Just started: the keeper is given copies of its master and pidfd.
    Register,
    /// Taken over from the keeper: it already holds this terminal, and
    /// `take_orphans` made it this server's, so it is not registered again.
    /// It is closed in the keeper when it ends, as every terminal held is.
    TakenOver,
}

impl Terminals {
    /// Takes the terminals a crashed server left from the keeper (the one
    /// call that waits on it, bounded, made once as the router starts, before
    /// any window is served) and keeps them until each is taken over or
    /// closed. How many were taken, the terminals the keeper reported ended
    /// during the restart, and whether the keeper's list was whole.
    pub(in crate::router) fn take_orphans(&mut self) -> (usize, Vec<EndedOrphan>, bool) {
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
    pub(in crate::router) fn orphan_ids(&self) -> Vec<TerminalId> {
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
    pub(in crate::router) fn adopt(
        &mut self,
        id: TerminalId,
        now: Instant,
    ) -> Result<(), PtyError> {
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
    pub(in crate::router) fn build_taken(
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
    pub(in crate::router) fn unplaced(&self) -> Vec<TerminalId> {
        let mut ids: Vec<TerminalId> = self.built.keys().copied().collect();
        ids.sort_unstable();
        ids
    }

    /// The keeper.
    pub(in crate::router) fn keeper(&self) -> Arc<dyn TerminalKeeper> {
        Arc::clone(&self.keeper)
    }

    /// Closes in the keeper every orphan not taken over (one the model did
    /// not place: an id already live), so no program runs unseen.
    pub(in crate::router) fn close_orphans_left(&mut self) {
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
    pub(in crate::router) fn keep_late_orphan(&mut self, orphan: Orphan) {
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
    pub(in crate::router) fn close_orphan(&self, orphan: Orphan) {
        let id = orphan.id;
        drop(orphan);
        self.keeper.close(id);
    }

    /// Holds terminal `id`, from now on closed in the keeper whichever way it
    /// ends. A terminal just started is registered with the keeper first
    /// ([`Keeping`]); one whose copies cannot be had (a scripted one, or no
    /// descriptors left) is not registered, and works all the same.
    pub(super) fn hold(&mut self, id: TerminalId, handle: Box<dyn TerminalIo>, keeping: Keeping) {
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

    /// Closes terminal `t` in the keeper (unless a stop after a panic
    /// already did), kills it and lets go of its handle; its reader then
    /// reports the exit.
    pub(in crate::router) fn kill(&mut self, t: TerminalId) {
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
    pub(in crate::router) fn kill_all(&mut self) -> bool {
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
    pub(in crate::router) fn keeps(&self) -> bool {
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
    pub(in crate::router) fn leave_to_keeper(&mut self) -> usize {
        let left = self.terms.len();
        for (_, held) in self.terms.drain() {
            // Invariant: the process exits next (see above); a handle's drop would kill its program.
            std::mem::forget(held.io);
        }
        self.stopped.clear();
        self.orphans.clear();
        left
    }

    /// Stops terminal `t` after a panic in `what`: logs it at `error`,
    /// closes it in the keeper (the first time), kills it (its reader then
    /// reports the exit as usual) and drops its later events until that exit.
    /// `true` the first time `t` is stopped.
    #[must_use = "the stopped notice is the router's job"]
    pub(in crate::router) fn stop(
        &mut self,
        t: TerminalId,
        what: &'static str,
        panic: &str,
    ) -> bool {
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
    pub(in crate::router) fn is_stopped(&self, t: TerminalId) -> bool {
        self.stopped.contains(&t)
    }

    /// Terminal `t`'s process ended: its handle is dropped and it is no
    /// longer stopped. A program that exited by itself is closed in the
    /// keeper now; a terminal killed or stopped was closed then.
    pub(in crate::router) fn ended(&mut self, t: TerminalId) {
        let held = self.terms.remove(&t).is_some();
        let stopped = self.stopped.remove(&t);
        if held && !stopped {
            self.keeper.close(t);
        }
    }
}
