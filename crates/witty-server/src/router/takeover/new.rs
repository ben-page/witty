//! The newer server's side of an upgrade (see `takeover`): started by the keeper to take over from an older build's
//! server, it receives the state part on the takeover thread (`incoming`), builds every terminal the keeper hands over
//! paused with its screen, restores the layout keeping every id, says `Ready`, and on `Released` resumes the
//! terminals, listens on the listeners it was handed (or binds its own), goes on with the messages between agents as
//! the older server saved them last, and binds the control socket. Until then it accepts no connection and reads no
//! terminal, and saves nothing: the older server's files are what an abort leaves.
//!
//! The fallback steps, decided here:
//! 1. **Full**: the layout decodes: it is restored, each terminal with its screen. `Ready.kept_layout` is true.
//! 2. **No layout**: the layout is refused (`LayoutDecodeError::Newer` or `Corrupt`, or this server reads no layout
//!    as bytes): every terminal goes to a workspace named "Recovered", one tab each, with its screen.
//! 3. **Processes only**: the older server speaks another version of the state part (`Refused`): the layouts come
//!    from disk (saved there as the upgrade began), else "Recovered"; the screens start blank and each program is
//!    asked to redraw; after `Released` the server binds its own listeners and takes its own locks.
//! 4. **Nothing**: a terminal the older server sent a screen for that the keeper did not hand over, one that cannot be
//!    built or placed, the restore panicking, a bound passing, the older server's `Abort`, a stop asked before
//!    `Released`, or anything failing before `Released`, or a listener that cannot start after it: the older server is
//!    told `Abort` (before the go-ahead for `Ready`; after it the channel is only shut down, which ends the older
//!    server's read at once), the keeper that the takeover failed, and the router ends without dropping anything
//!    (`Served::Aborted`): a dropped terminal would hang its program up. After `Ready` the older server cannot serve on
//!    (it relaunched its windows and exits): the keeper gives the terminals back to it while it runs, else leaves them
//!    with this server. Once both have exited, it restarts the start command of the one that exited last, which takes
//!    the terminals as after a crash: the programs survive, their screens do not.
//!
//! A stop asked after `Released` is kept until the listening starts, within binding's own bounds: the takeover
//! completes, then the server stops as any server does (layouts saved, every terminal ended). Giving up instead would
//! leave every terminal to a crash's recovery, the older server having let go of everything.
//!
//! `Ready.kept_layout` says whether the older server's workspace ids are valid here: true when a layout was restored
//! and every one of its workspaces kept its id, unless every terminal had to go to "Recovered".
//!
//! The file stays whole: it is one sequence, the new server's stages in the order they run, each handler leading to
//! the next or to the abort; only its takeover thread is its own module (`incoming`).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Sender, bounded};
use witty_core::{
    Effect, LayoutDecodeError, SavedLayout, SavedPane, SavedTerminal, TerminalId, WorkspaceId,
};
use witty_platform::{SeqStream, claim_listener};
use witty_protocol::WireText;
use witty_protocol::handoff::Takeover;
use witty_pty::IntegrationDir;

use super::incoming::{self, IncomingEvent, LastMessages, LayoutIn, Received};
use super::peer::send;
use crate::listener::ListenPlan;
use crate::router::Router;
use crate::router::panics::contained;
use crate::router::restore::warn_over_the_cap;
use crate::{Listeners, TakeoverStage, Upgrade};

/// Where the new server's takeover stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// Waiting for the state part and the terminals.
    Receiving,
    /// `Ready` said; waiting for `Released`.
    AwaitingRelease,
    /// `Released` came: the older server let go of everything; waiting for the listeners, with no bound of its own
    /// (binding has its own). A stop asked now waits for them.
    Binding,
}

/// The takeover under way, until the listeners came.
pub(in crate::router) struct Incoming {
    id: u64,
    stage: Stage,
    channel: Arc<SeqStream>,
    /// When the current stage's bound passes.
    deadline: Instant,
    /// Where to give up on purpose (the abort tests).
    fail_at: Option<TakeoverStage>,
    /// The router's word to the thread: say `Ready` with this `kept_layout`. Dropped, the thread ends.
    ready: Sender<bool>,
    /// The terminals built, paused until `Released`.
    taken: Vec<TerminalId>,
    /// The fresh shells the restore asks for (a leaf whose terminal ended before the upgrade): started once
    /// released, since nothing starts while the older server may still serve.
    deferred: Vec<Effect>,
    /// What listening needs besides the listener.
    plan: Option<ListenPlan>,
    /// How long a server no window reached waits for one, counted again once listening starts.
    no_client: Option<Duration>,
    /// The workspaces the older server's windows relaunch to, when the layout was kept: a plain attach waits for
    /// them once listening starts (see `reattach`).
    reattach: BTreeSet<WorkspaceId>,
    /// A stop asked in `Binding`: the server stops once listening starts.
    stop_kept: bool,
}

impl Incoming {
    /// When the current stage's bound passes, if it has one.
    pub(super) fn deadline(&self) -> Option<Instant> {
        (self.stage != Stage::Binding).then_some(self.deadline)
    }
}

impl Router {
    /// Starts taking over from an older build's server as `upgrade` says (see the module docs); `plan` starts the
    /// listening once it has.
    pub(in crate::router) fn begin_incoming(&mut self, upgrade: Upgrade, plan: ListenPlan) {
        tracing::info!(
            old = upgrade.old,
            "taking over from an older build's server"
        );
        // Nothing is saved until released.
        self.layouts.hold(&SavedLayout::default());
        let Upgrade {
            channel,
            old,
            bind_own,
            install_integration,
            fail_at,
            speaks,
        } = upgrade;
        self.takeover.last_id += 1;
        let id = self.takeover.last_id;
        let channel = Arc::new(channel);
        let (ready, ready_rx) = bounded(1);
        self.takeover.incoming = Some(Incoming {
            id,
            stage: Stage::Receiving,
            channel: Arc::clone(&channel),
            deadline: self.now.at + self.intervals.takeover_wait,
            fail_at,
            ready,
            taken: Vec::new(),
            deferred: Vec::new(),
            plan: Some(plan),
            no_client: self
                .no_client_until
                .map(|until| until.saturating_duration_since(self.now.at)),
            reattach: BTreeSet::new(),
            stop_kept: false,
        });
        if self.injected(TakeoverStage::Hello) {
            return;
        }
        let cx = incoming::Context {
            old,
            speaks,
            keeper: self.terminals.keeper(),
            loader: self.persist.loader(),
            agents: self.agents.service(),
            bind_own,
            install_integration,
            ready: ready_rx,
            fail_at,
        };
        if let Err(e) = incoming::spawn(id, channel, cx, self.takeover.tx.clone()) {
            self.abort_incoming(&format!("the takeover thread did not start: {e}"));
        }
    }

    /// The takeover thread of takeover `id` reports.
    pub(super) fn incoming_event(&mut self, id: u64, event: IncomingEvent) {
        if self.takeover.incoming.as_ref().is_none_or(|i| i.id != id) {
            tracing::debug!(id, ?event, "a report of a takeover that ended");
            return;
        }
        match event {
            IncomingEvent::Received(r) => self.build_received(*r),
            IncomingEvent::Released => {
                if let Some(i) = self.takeover.incoming.as_mut() {
                    i.stage = Stage::Binding;
                }
                tracing::info!("the old server released everything");
            }
            IncomingEvent::Bound {
                listeners: Ok(listeners),
                integration,
                mailbox,
            } => self.take_over_listening(listeners, integration, mailbox),
            IncomingEvent::Bound {
                listeners: Err(why),
                ..
            } => {
                self.abort_incoming(&format!("no listener to serve on: {why}"));
            }
            IncomingEvent::Failed(why) => self.abort_incoming(&why),
        }
    }

    /// The state part and the terminals came: builds each terminal paused with its screen, restores the layout
    /// (the fallback steps), and has the thread say `Ready`. Any failure is an abort.
    fn build_received(&mut self, r: Received) {
        if self.injected(TakeoverStage::State) {
            return;
        }
        let Received {
            layout,
            screens,
            terminals,
        } = r;
        let handed: BTreeSet<TerminalId> = terminals.iter().map(|t| t.id).collect();
        let missing: Vec<String> = screens
            .keys()
            .filter(|t| !handed.contains(t))
            .map(|t| t.get().to_string())
            .collect();
        if !missing.is_empty() {
            let why = format!(
                "the keeper did not hand over terminal {}",
                missing.join(", ")
            );
            return self.abort_incoming(&why);
        }
        let taken = match self.terminals.build_taken(terminals, screens, self.now.at) {
            Ok(taken) => taken,
            Err(why) => return self.abort_incoming(&why),
        };
        if let Some(i) = self.takeover.incoming.as_mut() {
            i.taken.clone_from(&taken);
        }
        if self.injected(TakeoverStage::Terminals) {
            return;
        }
        let saved = self.layout_to_restore(layout);
        let kept_layout = match self.restore_taken(saved, &taken) {
            Ok(kept) => kept,
            Err(why) => return self.abort_incoming(&why),
        };
        self.refresh_colors();
        // `Ready` is the takeover thread's stage: it says `Abort` in `Ready`'s place.
        if self.injected(TakeoverStage::Restore) {
            return;
        }
        let wait = self.intervals.takeover_wait;
        let now = self.now.at;
        if let Some(i) = self.takeover.incoming.as_mut() {
            let _ = i.ready.send(kept_layout);
            i.stage = Stage::AwaitingRelease;
            i.deadline = now + wait;
        }
        tracing::info!(
            terminals = taken.len(),
            kept_layout,
            "built every terminal paused and restored the layout; ready"
        );
    }

    /// The layouts to restore from `layout`: `None` when there are none to read (fallback steps 2 and 3 without a
    /// readable file), and every terminal goes to "Recovered".
    fn layout_to_restore(&self, layout: LayoutIn) -> Option<SavedLayout> {
        match layout {
            LayoutIn::Sent(bytes) => {
                let Some(codec) = self.takeover.codec.as_ref() else {
                    tracing::warn!(
                        "this server reads no layout as bytes; recovering every terminal"
                    );
                    return None;
                };
                match codec.decode(&bytes) {
                    Ok(saved) => Some(saved),
                    Err(e @ (LayoutDecodeError::Newer { .. } | LayoutDecodeError::Corrupt(_))) => {
                        tracing::warn!(error = %e, "the old server's layout cannot be read; recovering every terminal");
                        None
                    }
                }
            }
            LayoutIn::Disk(Ok(saved)) => Some(saved),
            LayoutIn::Disk(Err(why)) => {
                tracing::warn!(
                    why,
                    "no layout on disk to restore; recovering every terminal"
                );
                None
            }
        }
    }

    /// Restores `saved` (or none: every terminal to "Recovered") with the terminals `taken` in their places; the
    /// fresh shells it asks for wait until released. Whether the older server's workspace ids are valid here
    /// (`Ready.kept_layout`): then the workspaces a window showed are those its windows relaunch to (see `reattach`).
    /// `Err` when the restore panicked or a terminal found no place.
    fn restore_taken(
        &mut self,
        saved: Option<SavedLayout>,
        taken: &[TerminalId],
    ) -> Result<bool, String> {
        let restored = saved.is_some();
        let layout = saved.unwrap_or_default();
        warn_over_the_cap(&layout);
        let workspaces: Vec<Option<WorkspaceId>> = layout.workspaces.iter().map(|w| w.id).collect();
        let shown: BTreeSet<WorkspaceId> = layout
            .workspaces
            .iter()
            .filter(|w| w.shown)
            .filter_map(|w| w.id)
            .collect();
        let placed = saved_terminals(&layout)
            .into_iter()
            .any(|t| taken.contains(&t));
        let (model, agents, now) = (&mut self.model, &self.agents, self.now.unix);
        let resume = |a: &_, s: &_| agents.resume_command(a, s);
        let fx = contained("restoring the layout handed over", || {
            model.restore(layout, taken, &resume, now)
        })
        .ok_or("restoring the layout failed")?;
        let (deferred, now_fx): (Vec<Effect>, Vec<Effect>) = fx
            .into_iter()
            .partition(|e| matches!(e, Effect::SpawnTerminal { .. }));
        if let Some(i) = self.takeover.incoming.as_mut() {
            i.deferred = deferred;
        }
        self.apply(now_fx);
        let unplaced = self.terminals.unplaced();
        if !unplaced.is_empty() {
            let ids: Vec<String> = unplaced.iter().map(|t| t.get().to_string()).collect();
            return Err(format!("terminal {} found no place", ids.join(", ")));
        }
        // Each saved workspace kept its id, and no two had the same.
        let distinct: BTreeSet<&Option<WorkspaceId>> = workspaces.iter().collect();
        let ids_kept = distinct.len() == workspaces.len()
            && workspaces
                .iter()
                .all(|id| id.is_some_and(|id| self.model.workspace(id).is_some()));
        let kept = restored && ids_kept && (taken.is_empty() || placed);
        if kept && let Some(i) = self.takeover.incoming.as_mut() {
            i.reattach = shown;
        }
        Ok(kept)
    }

    /// The older server let go of everything and `listeners` are this server's: new shells load the shell integration
    /// scripts `integration` installed, every terminal resumes, the listening starts, a plain attach waits for the
    /// relaunched windows (`reattach`), the messages between agents go on from `mailbox`, the fresh shells start and
    /// the keeper is told. A listener that cannot start is an abort, though nothing is told to the older server, which
    /// has gone.
    fn take_over_listening(
        &mut self,
        listeners: Listeners,
        integration: Option<IntegrationDir>,
        mailbox: LastMessages,
    ) {
        let Some(mut incoming) = self.takeover.incoming.take() else {
            return;
        };
        // Before any shell of this server starts: the fresh shells below, and any a window asks for once listening.
        self.terminals.set_integration_dir(integration);
        let Listeners {
            server,
            hooks,
            locks,
        } = listeners;
        // Connections see this process as their peer from now on, not the older server that made the socket.
        if let Err(e) = claim_listener(&server) {
            tracing::warn!(error = %e, "windows will see the old server as this socket's process");
        }
        let started = match incoming.plan.take() {
            Some(plan) => plan.start(server).map_err(|e| e.to_string()),
            None => Err("it was started already".to_owned()),
        };
        match started {
            Ok(listening) => self.listening = Some(listening),
            Err(e) => {
                self.takeover.incoming = Some(incoming);
                return self.abort_incoming(&format!("could not start listening: {e}"));
            }
        }
        if let Some(hooks) = hooks
            && !self.agents.listen_hooks(hooks)
        {
            tracing::warn!("the hook socket was not taken; agents' hooks stay silent");
        }
        // Held for as long as this server runs, and handed over in a later upgrade.
        if locks.is_some() {
            self.takeover.locks = locks;
        }
        for t in &incoming.taken {
            if let Some(io) = self.terminals.get(*t) {
                io.resume();
            }
        }
        self.layouts.unhold(self.now.at);
        self.take_over_messages(mailbox, &incoming.taken);
        self.no_client_until = incoming.no_client.and_then(|d| self.now.at.checked_add(d));
        // The older server's windows relaunch to the workspaces they showed: a plain attach must not take one first.
        self.begin_reattach(std::mem::take(&mut incoming.reattach));
        self.apply_restored(std::mem::take(&mut incoming.deferred));
        let text = format!(
            "The new build took over {} terminal{}.",
            incoming.taken.len(),
            if incoming.taken.len() == 1 { "" } else { "s" }
        );
        tracing::info!(terminals = incoming.taken.len(), "took over; serving");
        self.tell_keeper_what_it_can_hand_over();
        self.terminals.keeper().takeover_result(true, &text);
        if incoming.stop_kept {
            tracing::info!("listening; the stop asked while binding goes ahead");
            self.takeover.stop_due = true;
        }
    }

    /// Goes on with the messages between agents as the older server left them, `saved`, for the agents in the terminals
    /// `taken`, and takes the agents' calls from now on. Without the older server's last save, the copy in the file, or
    /// else what this server read at its start, is the best there is. That can lack a No of the user, so every pair of
    /// agents asks them before its next message.
    fn take_over_messages(&mut self, saved: LastMessages, taken: &[TerminalId]) {
        match saved {
            LastMessages::Whole(saved) => self.messages.reload(saved),
            LastMessages::Older(saved) => {
                tracing::warn!(
                    "the old server's last save of the messages between agents is missing; some may be lost"
                );
                self.messages.reload(saved);
                self.messages.ask_every_pair();
            }
            LastMessages::Unread(why) => {
                tracing::warn!(why, "the last messages between agents may be lost");
                self.messages.ask_every_pair();
            }
        }
        self.keep_message_terminals(taken);
        self.control.listen();
    }

    /// A stop asked while taking over: `true` when it is kept until the listening starts (`Released` came, see the
    /// module docs), `false` when the takeover must give up instead.
    pub(in crate::router) fn keep_stop(&mut self) -> bool {
        let Some(i) = self.takeover.incoming.as_mut() else {
            return false;
        };
        if i.stage != Stage::Binding {
            return false;
        }
        tracing::info!("asked to stop after Released; stopping once listening");
        i.stop_kept = true;
        true
    }

    /// A bound passed before `Released`: an abort.
    pub(in crate::router) fn expire_incoming(&mut self) {
        let due = self
            .takeover
            .incoming
            .as_ref()
            .and_then(Incoming::deadline)
            .is_some_and(|d| self.now.at >= d);
        if due {
            let wait = self.intervals.takeover_wait;
            self.abort_incoming(&format!("the old server did not answer within {wait:?}"));
        }
    }

    /// `true`, and the takeover aborted, when `stage` is where this server gives up on purpose.
    fn injected(&mut self, stage: TakeoverStage) -> bool {
        let at = self.takeover.incoming.as_ref().and_then(|i| i.fail_at);
        if at != Some(stage) {
            return false;
        }
        self.abort_incoming(&incoming::injected(stage));
        true
    }

    /// The takeover does not happen, `why`: before the go-ahead for `Ready` the older server is told `Abort` (it
    /// serves on); in every stage the channel is shut down, which ends the thread's read and the older server's at
    /// once; the keeper is told, and the router ends without dropping anything. Nothing when no takeover runs.
    pub(in crate::router) fn abort_incoming(&mut self, why: &str) {
        let Some(incoming) = self.takeover.incoming.take() else {
            return;
        };
        tracing::warn!(why, "the takeover did not happen; this server ends");
        if incoming.stage == Stage::Receiving {
            let abort = Takeover::Abort {
                reason: WireText::cut(why),
            };
            if let Err(e) = send(&incoming.channel, &abort, &[]) {
                tracing::debug!(error = %e, "Abort did not reach the old server");
            }
        }
        // Already shut by the peer is fine: the thread ends either way.
        let _ = incoming.channel.shutdown(std::net::Shutdown::Both);
        let text = format!("The new build's server did not take over: {why}.");
        self.terminals.keeper().takeover_result(false, &text);
        self.takeover.aborted = true;
    }
}

/// Every terminal id `layout` names, scratch terminals included.
fn saved_terminals(layout: &SavedLayout) -> Vec<TerminalId> {
    fn walk(pane: &SavedPane, out: &mut Vec<TerminalId>) {
        match pane {
            SavedPane::Leaf(t) => out.extend(t.id),
            SavedPane::Split { a, b, .. } => {
                walk(a, out);
                walk(b, out);
            }
        }
    }
    let mut out = Vec::new();
    for w in &layout.workspaces {
        for tab in &w.tabs {
            if let Some(tree) = tab.tree() {
                walk(tree, &mut out);
            }
        }
        out.extend(w.scratch.as_ref().and_then(|t: &SavedTerminal| t.id));
    }
    out
}

#[cfg(test)]
mod cap_tests;
#[cfg(test)]
mod clock_tests;
