//! The end of an upgrade before `Ready` on the older server's side (see `takeover`): an abort, which serves what was
//! held, and a stop, which does not.

use std::collections::VecDeque;

use witty_core::WindowId;
use witty_protocol::{ClientMsg, ServerMsg, WireText};

use super::held::Taken;
use super::{TakeoverMsg, TakeoverState, peer};
use crate::router::{Router, RouterMsg};

impl Router {
    /// The current stage's bound passed before `Ready`: an abort.
    pub(in crate::router) fn expire_takeover(&mut self) {
        if self.takeover.deadline().is_some_and(|d| self.now.at >= d) {
            let wait = self.intervals.takeover_wait;
            self.abort_takeover(&format!("the new server did not answer within {wait:?}"));
        }
    }

    /// The upgrade does not happen, `why`: the new server is told `Abort` and the channel shut down (it exits), the
    /// readers resume, the saver goes on, the held exits are applied and the held orphans taken over. The held commands
    /// of the windows served are then replayed, each in a turn of its own as if it had just come, before the inbox is
    /// read again; then [`finish_abort`](Self::finish_abort), then the held commands of the windows that waited to
    /// attach. Nothing when no handoff runs, or once it handed over.
    pub(in crate::router) fn abort_takeover(&mut self, why: &str) {
        let Some(commands) = self.end_handoff(Ending::Abort, why) else {
            return;
        };
        // First, so that a yes among what was held is carried out.
        self.agents.go_on_with_setups();
        // A window neither served nor waiting has left: what it sent goes with it.
        let waiting = |w| self.takeover.waiting.iter().any(|l| l.window == w);
        let (mut served, mut late) = (Vec::new(), Vec::new());
        for (w, m) in commands {
            if self.connections.any(w).is_some() {
                served.push(RouterMsg::FromClient(w, m));
            } else if waiting(w) {
                late.push(RouterMsg::FromClient(w, m));
            }
        }
        tracing::info!(
            why,
            commands = served.len() + late.len(),
            "the upgrade aborted; replaying the commands held during it"
        );
        let replay = &mut self.takeover.replay;
        replay.extend(served);
        replay.push_back(RouterMsg::Takeover(TakeoverMsg::Replayed {
            why: why.to_owned(),
        }));
        replay.extend(late);
    }

    /// The held commands of the windows served when the handoff aborted, `why`, were replayed: every window is told
    /// `UpgradeAborted`, then the windows that waited attach and the tabs that waited are placed.
    pub(super) fn finish_abort(&mut self, why: &str) {
        self.tell_aborted(why);
        for link in std::mem::take(&mut self.takeover.waiting) {
            self.attach(link);
        }
        // Those whose lookup was not answered are placed by their deadline, from the next turn on.
        for (p, ctx) in std::mem::take(&mut self.takeover.placements) {
            self.place_tab(p, Some(ctx));
        }
    }

    /// A stop came while a handoff runs, `why`: it ends as an abort does up to the held exits, which are applied while
    /// no terminal may start yet, but serves nothing on the way out: no shell is kept open for an exited one, the held
    /// orphans are closed in the keeper, and the held commands, the windows that waited (cut) and the tabs that waited
    /// are dropped, so no input is written and no terminal starts. Every window is told `UpgradeAborted`. Nothing when
    /// no handoff runs, or once it handed over.
    pub(in crate::router) fn abort_takeover_for_stop(&mut self, why: &str) {
        let Some(commands) = self.end_handoff(Ending::Stop, why) else {
            return;
        };
        tracing::info!(
            commands = commands.len(),
            "a stop drops the commands held during the upgrade"
        );
        for link in std::mem::take(&mut self.takeover.waiting) {
            link.hangup.shutdown();
        }
        self.takeover.placements.clear();
        self.tell_aborted(why);
    }

    /// Ends the handoff under way before `Ready`, `why`: the new server is told `Abort` ([`peer::say_abort`]) and the
    /// channel is shut down (it exits), the readers resume, the saver goes on and the held exits are applied, each as
    /// of when it came (ADR-0052). For an abort they are applied once terminals may start again, so a launched command
    /// that failed at once keeps a shell in its place, as it would have; for a stop, while none may (`Router::apply`
    /// refuses the shell and drops it without a session), since the stop ends everything next. Then the held orphans:
    /// an abort takes each over as one that just came ([`late_orphan`](Self::late_orphan)), a stop closes each in the
    /// keeper. The held commands, taken with the rest, so nothing held is left for a later handoff; `None` when no
    /// handoff runs, or once it handed over.
    fn end_handoff(
        &mut self,
        ending: Ending,
        why: &str,
    ) -> Option<VecDeque<(WindowId, ClientMsg)>> {
        if !self.takeover.handing_over() {
            return None;
        }
        let Taken {
            commands,
            exits,
            orphans,
        } = self.takeover.held.take();
        // A test's handoff (`set_paused`) has no channel and paused nothing; its commands are not replayed.
        let handoff = self.takeover.current.take();
        if let Some(handoff) = &handoff {
            peer::say_abort(&handoff.channel, why);
            // Already shut by the peer is fine: the thread ends either way.
            let _ = handoff.channel.shutdown(std::net::Shutdown::Both);
            self.resume(&handoff.paused);
            self.layouts.unhold(self.now.at);
        }
        if ending == Ending::Abort {
            // Before applying exits or replaying anything, including commands
            // sent before the windows could see the upgrade overlay.
            self.connections.protect_old_windows();
            self.takeover.state = TakeoverState::Idle;
        }
        for (t, code, at) in exits {
            self.terminal_exited_at(t, code, at);
        }
        self.takeover.state = TakeoverState::Idle;
        for orphan in orphans {
            match ending {
                Ending::Abort => self.late_orphan(orphan),
                Ending::Stop => {
                    tracing::info!(
                        terminal = orphan.id.get(),
                        "a stop closes an orphan held during the upgrade"
                    );
                    self.terminals.close_orphan(orphan);
                }
            }
        }
        handoff.map(|_| commands)
    }

    /// Tells every window the upgrade did not happen, `why`.
    pub(super) fn tell_aborted(&mut self, why: &str) {
        // An early refusal (including thread creation failure) takes no
        // handoff through end_handoff. Waiting windows attach after this.
        self.connections.protect_old_windows();
        self.agents.go_on_with_setups();
        tracing::warn!(why, "the upgrade did not happen; serving on");
        let text = format!(
            "The upgrade to the new build did not finish ({why}). This window and its terminals stay with the \
             build they run on."
        );
        self.connections.tell_windows(&ServerMsg::UpgradeAborted {
            text: WireText::cut(text),
        });
    }
}

/// How a handoff ends before `Ready` (see `Router::end_handoff`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// It aborted: the server serves on, and what was held is served.
    Abort,
    /// A stop: the server ends everything next, and serves nothing held.
    Stop,
}
