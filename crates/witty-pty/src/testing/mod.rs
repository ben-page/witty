//! Scripted terminals for tests (feature `testing`; shipped builds do not
//! compile it).
//!
//! [`ScriptedSpawner`] is a [`TerminalSpawner`] whose terminals run no
//! program; it takes terminals over too ([`TerminalSpawner::adopt`]), so a
//! server's takeover can be tested in process. Each holds a real [`TermState`](witty_term::TermState) in a
//! [`SharedTerm`](witty_term::ports::SharedTerm), and the test
//! drives it through its [`TerminalScript`]:
//! - [`output`](TerminalScript::output) feeds bytes through the production
//!   feed code (the reader's batch: parsed under the state lock, events bounded
//!   per batch of up to 1 MiB, replies queued, the sink called) on the
//!   caller's thread, and returns after the sink was called;
//! - what the server writes is recorded apart from the emulator's query
//!   replies ([`take_written`](TerminalScript::take_written),
//!   [`take_replies`](TerminalScript::take_replies));
//! - [`exit`](TerminalScript::exit) ends the terminal, and so does
//!   [`TerminalIo::kill`] unless the script [holds](TerminalScript::hold_kill)
//!   it;
//! - [`TerminalIo::begin_pause`] holds what the program writes, and its exit,
//!   until [`TerminalIo::resume`], as a PTY's kernel buffer holds them while
//!   its reader is parked; a terminal taken over paused starts so. The script
//!   can [refuse](TerminalScript::refuse_pause) a pause, as a reader that does
//!   not park in time makes [`TerminalIo::await_pause`] fail, and it records
//!   the thread each call of the pause ran on
//!   ([`pause_calls`](TerminalScript::pause_calls)).
//!
//! The sink's ordering contract holds whoever ends the terminal: `exited` is
//! called once, after the last `damaged` or `events`. Output and the end are
//! serialized by the script's own lock (taken before the state lock, never
//! after it); the sink is called under that lock but never under the state
//! lock. So a sink must not call back into the same terminal's `kill`, or the
//! script's `exit`, from inside a call.
//!
//! A held synchronized update is never flushed by a deadline (there is no
//! reader loop). [`cwd`](TerminalIo::cwd) is `None` unless
//! [`set_cwd`](TerminalScript::set_cwd) set it (a PTY reports the inherited
//! folder).

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use witty_core::TerminalId;
use witty_term::ports::{
    AdoptSpec, PtyError, SpawnSpec, TerminalIo, TerminalSink, TerminalSpawner,
};

pub mod conformance;
mod terminal;

pub use terminal::{ScriptedTerminal, TerminalScript};

/// Starts scripted terminals and records every spec it was asked to spawn.
#[derive(Default)]
pub struct ScriptedSpawner {
    terminals: Mutex<HashMap<TerminalId, TerminalScript>>,
    specs: Mutex<Vec<(TerminalId, SpawnSpec)>>,
    refused: Mutex<Vec<String>>,
    adopted: Mutex<Vec<TerminalId>>,
    refused_adoptions: Mutex<Vec<TerminalId>>,
}

impl ScriptedSpawner {
    /// A spawner that starts every program.
    #[must_use]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// The script of terminal `id`, once it was spawned (the latest, if the
    /// id was spawned twice).
    pub fn terminal(&self, id: TerminalId) -> Option<TerminalScript> {
        self.terminals.lock().get(&id).cloned()
    }

    /// Every spec passed to `spawn`, in order, refused ones included. The
    /// history does not keep the attempt's cancellation descriptor open.
    pub fn specs(&self) -> Vec<(TerminalId, SpawnSpec)> {
        self.specs.lock().clone()
    }

    /// From now on, spawning `program` (a spec's first word) fails.
    pub fn refuse(&self, program: &str) {
        self.refused.lock().push(program.to_owned());
    }

    /// Every terminal `adopt` was asked to take over, in order, refused ones included.
    pub fn adopted(&self) -> Vec<TerminalId> {
        self.adopted.lock().clone()
    }

    /// From now on, taking over terminal `id` fails.
    pub fn refuse_adoption(&self, id: TerminalId) {
        self.refused_adoptions.lock().push(id);
    }
}

impl TerminalSpawner for ScriptedSpawner {
    /// Records `spec`, then fails as a PTY spawn would for an empty shell, or
    /// with [`PtyError::Pty`] for a refused program. The folder is not checked.
    fn spawn(
        &self,
        id: TerminalId,
        mut spec: SpawnSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        spec.cancelled = None;
        self.specs.lock().push((id, spec.clone()));
        let program = spec.shell.first().ok_or(PtyError::EmptyShell { id })?;
        if self.refused.lock().contains(program) {
            return Err(PtyError::Pty {
                id,
                op: "spawn command",
                message: format!("the script refuses {program}"),
            });
        }
        let script = TerminalScript::start(id, &spec, sink);
        self.terminals.lock().insert(id, script.clone());
        Ok(Box::new(ScriptedTerminal(script)))
    }

    /// Records `id`, then fails with [`PtyError::Pty`] if the script refuses it; else starts a scripted terminal
    /// at 80 x 24 that the keeper's exit code ends (`TerminalScript` has it like a spawned one).
    fn adopt(
        &self,
        id: TerminalId,
        spec: AdoptSpec,
        sink: Arc<dyn TerminalSink>,
    ) -> Result<Box<dyn TerminalIo>, PtyError> {
        self.adopted.lock().push(id);
        if self.refused_adoptions.lock().contains(&id) {
            return Err(PtyError::Pty {
                id,
                op: "take over a terminal",
                message: "the script refuses it".to_owned(),
            });
        }
        let script = TerminalScript::adopt(id, spec, sink).map_err(|source| PtyError::Io {
            id,
            op: "start the exit watch",
            source,
        })?;
        self.terminals.lock().insert(id, script.clone());
        Ok(Box::new(ScriptedTerminal(script)))
    }
}
