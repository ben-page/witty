//! One pending start. Keep the model change, keeper registration and persistence in
//! the same turn, but let other windows use their terminals meanwhile. A worker
//! owns the blocking call until the router takes the handle by rendezvous. There
//! is no queued success that could outlive a cancelled start.

use std::collections::VecDeque;
use std::os::fd::AsFd;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, after, bounded, never, select_biased};
use witty_core::{Effect, TerminalId, WindowId};
use witty_platform::Waker;
use witty_protocol::ClientMsg;
use witty_term::ports::{PtyError, SpawnSpec, TerminalIo};

use super::{Router, RouterMsg};

const MAX_WORKERS: usize = 8;
const MAX_DEFERRED: usize = 64;

/// A worker may be in fork or the child blocked in chdir. An eventfd,
/// unlike a flag in memory, is shared across fork. Also signal on unwind.
struct CancelOnDrop(Waker);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.wake();
    }
}

type Outcome = Result<Box<dyn TerminalIo>, PtyError>;

pub(in crate::router) struct Starts {
    /// Messages needing the complete model. Replayed before the next inbox read.
    pub(in crate::router) deferred: VecDeque<RouterMsg>,
    pub(in crate::router) shutdown: bool,
    /// No view may publish a handle that is not yet held.
    pub(in crate::router) active: Option<TerminalId>,
    /// The worker drops its sender on return, including after abandonment.
    workers: Vec<Receiver<()>>,
    deadline: Receiver<Instant>,
    /// At boot keep every as-yet unstarted terminal in the model and on disk.
    /// Listen after one budget, continuing with one shell per turn thereafter.
    pub(in crate::router) pending: VecDeque<Effect>,
    restore: Option<Receiver<Instant>>,
    restore_expired: bool,
    stopped: bool,
}

impl Default for Starts {
    fn default() -> Self {
        Self {
            deferred: VecDeque::new(),
            shutdown: false,
            active: None,
            workers: Vec::new(),
            deadline: never(),
            pending: VecDeque::new(),
            restore: None,
            restore_expired: false,
            stopped: false,
        }
    }
}

impl Starts {
    pub(in crate::router) fn begin_restore(&mut self, wait: Duration) {
        self.restore = Some(after(wait));
    }

    pub(in crate::router) fn end_restore(&mut self) {
        self.restore = None;
        self.restore_expired = false;
    }

    /// One deadline for all attempts, including retry at home and fallback shells.
    pub(super) fn begin(&mut self, wait: Duration) {
        self.deadline = after(wait);
        self.stopped = false;
    }

    pub(super) fn stopped(&self) -> bool {
        self.stopped
    }

    fn stop(&mut self, id: TerminalId, reason: &str) -> Outcome {
        self.stopped = true;
        Err(PtyError::Pty {
            id,
            op: "start terminal",
            message: reason.into(),
        })
    }

    fn available(&mut self) -> bool {
        self.workers
            .retain(|worker| worker.try_recv().is_err_and(|e| e.is_empty()));
        self.workers.len() < MAX_WORKERS
    }

    pub(in crate::router) fn hold_restore(&mut self) -> bool {
        let Some(budget) = &self.restore else {
            return false;
        };
        self.restore_expired |= budget.try_recv().is_ok() || self.shutdown || !self.available();
        self.restore_expired
    }

    pub(in crate::router) fn ready(&mut self) -> bool {
        !self.shutdown && !self.pending.is_empty() && self.deferred.is_empty() && self.available()
    }

    pub(in crate::router) fn waiting(&self, t: TerminalId) -> bool {
        self.pending
            .iter()
            .any(|e| matches!(e, Effect::SpawnTerminal {id, ..} if *id == t))
    }

    /// A command cannot overtake a previous command or the attach from its window.
    fn holds(&self, window: WindowId) -> bool {
        self.deferred.iter().any(|m| match m {
            RouterMsg::Attach(link) => link.window == window,
            RouterMsg::ClientGone(w) | RouterMsg::FromClient(w, _) => *w == window,
            _ => false,
        })
    }
}

impl Router {
    pub(super) fn start_attempt(&mut self, id: TerminalId, mut spec: SpawnSpec) -> Outcome {
        let starts = &mut self.starts;
        if starts.shutdown {
            return starts.stop(id, "server is stopping");
        }
        if starts.deadline.try_recv().is_ok() {
            return starts.stop(id, "timed out");
        }
        if !starts.available() {
            return starts.stop(id, "too many blocked starts");
        }
        let (running, ended) = bounded(0);
        let (tx, result) = bounded(0);
        let cancel = match Waker::new() {
            Ok(waker) => CancelOnDrop(waker),
            Err(e) => return starts.stop(id, &format!("creating cancellation signal: {e}")),
        };
        spec.cancelled = match cancel.0.as_fd().try_clone_to_owned() {
            Ok(fd) => Some(Arc::new(fd)),
            Err(e) => return starts.stop(id, &format!("copying cancellation signal: {e}")),
        };
        let spawner = self.terminals.spawner.clone();
        let sink = self.terminals.sink.clone();
        let worker = std::thread::Builder::new()
            .name(format!("witty-start-{}", id.get()))
            .spawn(move || {
                let _running = running;
                // A panic during an active launch still belongs to the router
                // turn that requested it, including its keeper handoff policy.
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    spawner.spawn(id, spec, sink)
                }));
                if let Err(e) = tx.send(outcome)
                    && let Ok(Ok(handle)) = e.0
                {
                    // Never registered with the keeper. Dropping the handle also
                    // wakes the reader to finish the reap.
                    handle.kill();
                }
            });
        if let Err(e) = worker {
            return starts.stop(id, &format!("could not start a worker: {e}"));
        }
        starts.workers.push(ended);
        self.starts.active = Some(id);
        let outcome = self.wait_for_start(id, &result);
        self.starts.active = None;
        outcome
    }

    fn wait_for_start(
        &mut self,
        id: TerminalId,
        result: &Receiver<std::thread::Result<Outcome>>,
    ) -> Outcome {
        let owner = self
            .model
            .workspace_of(id)
            .and_then(|ws| self.model.workspace(ws))
            .and_then(|wk| wk.shown_in);
        // The ordinary turn flushes paced views when it returns. A second
        // output event may fall inside the interval while the worker waits.
        let mut flush = never();
        loop {
            // A flood must not turn the bound on deferred messages into a
            // blocked router. Yield the start and replay in the ordinary loop.
            if self.starts.deferred.len() >= MAX_DEFERRED {
                return self.starts.stop(id, "too many waiting requests");
            }
            let inbox = if self.takeover.replaying() || self.starts.restore.is_some() {
                never()
            } else {
                self.rx.clone()
            };
            select_biased! {
                recv(self.starts.deadline) -> _ => return self.starts.stop(id, "timed out"),
                recv(result) -> r => match r {
                    Ok(Ok(outcome)) => return outcome,
                    Ok(Err(panic)) => {
                        self.starts.active = None;
                        std::panic::resume_unwind(panic);
                    }
                    Err(_) => return self.starts.stop(id, "start worker failed"),
                },
                recv(self.shutdown) -> msg => {
                    if msg.is_ok() {
                        self.starts.shutdown = true;
                        return self.starts.stop(id, "server is stopping");
                    }
                    self.shutdown = never();
                }
                recv(flush) -> _ => {
                    self.flush_all_views();
                    flush = never();
                }
                recv(inbox) -> msg => {
                    let Ok(m) = msg else {
                        return self.starts.stop(id, "server is stopping");
                    };
                    let cancel = match &m {
                        RouterMsg::ClientGone(w) | RouterMsg::FromClient(w, ClientMsg::Detach) => Some(*w) == owner,
                        // Any window, including an empty one, can close an Overview
                        // row or quit everything. A tray or gone client cannot.
                        RouterMsg::FromClient(w, cmd)
                            if self.connections.get(*w).is_some() && !self.connections.is_tray(*w) =>
                        {
                            matches!(cmd, ClientMsg::QuitAll)
                                || matches!(cmd, ClientMsg::CloseTerminal {term} if TerminalId::from(*term) == id)
                        }
                        _ => false,
                    };
                    self.during_start(owner, m);
                    if self.view_pace.deadline().is_some() && flush.same_channel(&never()) {
                        flush = after(self.intervals.view_pace);
                    }
                    if cancel {
                        return self.starts.stop(id, "cancelled");
                    }
                }
            }
        }
    }

    fn during_start(&mut self, owner: Option<WindowId>, msg: RouterMsg) {
        let output = matches!(&msg, RouterMsg::TermEvents(t)
            if self.terminals.contains(*t) && self.connections.holder_of(*t) != owner);
        if output || self.can_serve(owner, &msg) {
            let blame = crate::router::panics::blamed(&msg);
            if self.dropped(blame) {
                self.discard(&msg);
                return;
            }
            if let Err(panic) =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.handle(msg)))
                && !self.after_panic(blame, &*panic)
            {
                std::panic::resume_unwind(panic);
            }
        } else {
            self.starts.deferred.push_back(msg);
        }
    }

    fn can_serve(&self, owner: Option<WindowId>, msg: &RouterMsg) -> bool {
        let RouterMsg::FromClient(w, cmd) = msg else {
            return false;
        };
        Some(*w) != owner
            && self.connections.shows(*w).is_some()
            && !self.starts.holds(*w)
            && matches!(
                cmd,
                ClientMsg::Text { .. }
                    | ClientMsg::Key { .. }
                    | ClientMsg::Mouse { .. }
                    | ClientMsg::Paste { .. }
                    | ClientMsg::PasteRaw { .. }
                    | ClientMsg::DropPaths { .. }
                    | ClientMsg::FocusReport { .. }
                    | ClientMsg::Resize { .. }
                    | ClientMsg::Scroll { .. }
                    | ClientMsg::ScrollToBottom { .. }
                    | ClientMsg::ScrollTo { .. }
                    | ClientMsg::ScrollToOffset { .. }
                    | ClientMsg::ScrollToTop { .. }
                    | ClientMsg::Span { .. }
                    | ClientMsg::SelectRange { .. }
                    | ClientMsg::Search { .. }
                    | ClientMsg::SearchVisible { .. }
                    | ClientMsg::QuickSelect { .. }
                    | ClientMsg::LinkAt { .. }
                    | ClientMsg::Sync { .. }
            )
    }
}

#[cfg(test)]
mod tests;
