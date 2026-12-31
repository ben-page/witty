//! The router's loop: waits for the next message, signal or timer, runs one turn under a panic guard, and ends as
//! the turn decides (see `panics`, `exit` and `takeover` for how each end lets go). A panic past the turn's guard is
//! the router thread's own guard's (`escape`).

use std::panic::{self, AssertUnwindSafe};
use std::time::Instant;

use crossbeam_channel::{Select, at, never, select};

use super::panics::{self, contained};
use super::{Moment, Router, RouterEnd, RouterMsg};
use crate::LiveSettings;

/// What a loop turn of the router came to.
pub(super) enum Turn {
    Continue,
    Exit,
    /// The upgrade released everything to the newer build's server.
    HandedOver,
    /// As an upgrade's new server, it gave up.
    Aborted,
}

/// Why the router's wait ended.
pub(super) enum Wake {
    Msg(RouterMsg),
    /// A timer is due (or nothing happened).
    Timeout,
    /// End everything and exit.
    Shutdown,
    /// A changed `config.toml` arrived.
    Live(LiveSettings),
    /// The live settings channel's sender is gone.
    LiveGone,
    /// The shutdown channel's sender is gone.
    ShutdownGone,
}

impl Router {
    /// The loop of [`run`](Self::run) and [`run_takeover`](Self::run_takeover): runs turns until one ends the
    /// router, and says how. What the end lets go of is [`conclude`](Self::conclude)'s.
    pub(super) fn serve_loop(&mut self) -> RouterEnd {
        let mut next_poll = self.status.next_poll_after(self.now.at);
        loop {
            if self.takeover.aborted() {
                break RouterEnd::Aborted;
            }
            let wake = self.next(next_poll);
            // The turn's one clock reading, taken as the wait ends.
            let now = Moment::read();
            let mut blame = None;
            // Going on after a panic is safe only when it is blamed on a
            // terminal the router holds (`contain`): that terminal is killed
            // and its events dropped, and its exit then clears what the model
            // holds for it; the emulator lock is a `parking_lot` mutex, which
            // unlocks on unwind and does not poison. Any other panic ends
            // everything, reading the model only to record and close it.
            let turn = panic::catch_unwind(AssertUnwindSafe(|| {
                self.turn(wake, now, &mut blame, &mut next_poll)
            }));
            match turn {
                Ok(Turn::Continue) => {}
                Ok(Turn::Exit) => break RouterEnd::Clean,
                Ok(Turn::HandedOver) => break RouterEnd::HandedOver,
                Ok(Turn::Aborted) => break RouterEnd::Aborted,
                // Past `Ready` everything is the new server's: nothing here may end it, panic or not.
                Err(_) if self.takeover.handed_over() => {
                    tracing::error!("a panic while handing over; exiting as handed over");
                    break RouterEnd::HandedOver;
                }
                // Before it took over, the terminals built are the older server's: none may end.
                Err(_) if self.takeover.is_incoming() => {
                    contained("giving up the takeover after a panic", || {
                        self.abort_incoming("this server panicked");
                    });
                    break RouterEnd::Aborted;
                }
                Err(p) => {
                    if !self.after_panic(blame, &*p) {
                        break RouterEnd::Panicked;
                    }
                }
            }
        }
    }

    /// Lets go of what the router holds as `end` says, and returns how it ended: handed over or aborted, nothing is
    /// dropped; left to the keeper, only the queued saves are waited for and nothing is dropped; else the exit's
    /// steps run ([`finish_exit`](Self::finish_exit)), and a panic in one makes it [`RouterEnd::Panicked`].
    pub(super) fn conclude(mut self, mut end: RouterEnd) -> RouterEnd {
        // Read-only Git children belong to this server alone, even when the terminals
        // have already been handed off. No client is waiting on the router at this point.
        contained("stopping Git readers", || self.git.shutdown());
        contained("stopping hosting workers", || self.hosting.shutdown());
        if matches!(end, RouterEnd::HandedOver | RouterEnd::Aborted) {
            // The terminals, the listeners and the locks are another server's now (the newer build's, or the older
            // build's again after an aborted takeover): nothing here may end, close or save anything on the way out.
            // Dropping a terminal's handle would hang its program up, a listener's drop would remove the socket
            // file, and the writer would save. So nothing of the router is dropped: the process exits next
            // (`Served::HandedOver` or `Served::Aborted`), which closes this process's copies only.
            std::mem::forget(self);
            return end;
        }
        if self.left_to_keeper {
            // As after a crash: no window is told it closed, and nothing new
            // is saved. Only the saves queued before the panic are waited for
            // (bounded): they were true.
            panics::contained("waiting for the last save", || self.persist.finish());
            // Nothing of the router is dropped either: a terminal whose leave panicked half-way is still held, and
            // its handle's drop would hang its program up. The process exits next
            // (`ServerError::TerminalsLeftToKeeper`), which closes this process's copies only; the keeper's keep the
            // programs running.
            std::mem::forget(self);
            return RouterEnd::LeftToKeeper;
        }
        if !self.finish_exit() {
            end = RouterEnd::Panicked;
        }
        end
    }

    /// One loop turn: handles `wake`, lets go of the connections whose queue
    /// refused a message ([`drop_overflowed`](Self::drop_overflowed)), then
    /// runs the timers and sends the paced views whose interval ended
    /// ([`flush_views`](Self::flush_views)). While a message is handled,
    /// `blame` names the terminal a panic would be blamed on.
    pub(super) fn turn(
        &mut self,
        wake: Wake,
        now: Moment,
        blame: &mut Option<panics::Blame>,
        next_poll: &mut Instant,
    ) -> Turn {
        self.now = now;
        match wake {
            Wake::Msg(m) => {
                *blame = panics::blamed(&m);
                if self.dropped(*blame) {
                    self.discard(&m);
                } else {
                    self.handle(m);
                }
                *blame = None;
            }
            Wake::Live(s) => self.apply_live(s),
            // A disconnected channel is ready on every wait: stop watching it.
            Wake::LiveGone => self.live = never(),
            Wake::Timeout => {}
            Wake::ShutdownGone => {
                // Nobody can signal any more: stop watching (a
                // disconnected channel is ready on every wait).
                self.shutdown = never();
            }
            Wake::Shutdown => {
                // Taking over from an older server, this server gives up (the terminals are the older one's), unless
                // the older one released everything: then it stops once it listens (see `takeover`'s `new`).
                if !self.takeover.is_incoming() {
                    return self.stop_for_restart();
                }
                if !self.keep_stop() {
                    self.abort_incoming("the new server was asked to stop");
                    return Turn::Aborted;
                }
            }
        }
        if self.takeover.handed_over() {
            return Turn::HandedOver;
        }
        if self.takeover.take_stop_due() {
            return self.stop_for_restart();
        }
        self.messages.withdraw_gone(now.unix_ms);
        // The one point a turn lets overflowed connections go: after the
        // message, before the timers (see `connections`).
        self.drop_overflowed();
        self.expire_takeover();
        self.expire_incoming();
        if self.takeover.aborted() {
            return Turn::Aborted;
        }
        self.expire_drop();
        self.expire_clipboard();
        self.settle_reattach();
        // A tab waiting for its placement waits out an upgrade too, and an abort's replay (see `takeover`).
        let serving = !self.takeover.is_active() && !self.takeover.replaying();
        if serving {
            self.expire_placements();
            if !self.ending && self.starts.ready() {
                self.resume_restore();
            }
        }
        self.expire_git();
        self.service_reruns();
        self.save_layouts_if_due();
        self.run_notices();
        self.save_messages_if_changed();
        self.publish_messages();
        // After the message and the timers above, any of which can move a
        // terminal out of a window's reach (an expired tab drop, for one).
        // Not while an upgrade runs: written after the old server waited for
        // its writers, a release could still wait in one when it exits; those
        // owed as the upgrade began were written before that wait. After an
        // abort, once what it held is replayed.
        if serving {
            self.release_lost_presses();
        }
        self.tick_status();
        if let Some(next) = self.status.poll_due(now.at, *next_poll) {
            self.poll_status();
            self.poll_busy_all();
            self.observe_unshown_cwds();
            *next_poll = next;
        }
        // After the timers, whose views carry a pending view early; before the Overview, which a flushed view marks.
        self.flush_views();
        // `publish_overview` takes the marks, so read them first: attention and
        // status changes set one, and they are what the count follows. Either
        // mark counts, so an Overview waiting for its interval does not hold
        // the count back.
        let stale = self.overview.is_stale();
        self.publish_overview();
        if stale {
            self.publish_needs_you();
        }
        // An upgrade under way decides when this server ends: the new server holds copies of its listeners.
        if self.takeover.is_active() {
            return Turn::Continue;
        }
        if self.connections.had_client() && self.nothing_left() {
            tracing::info!("no terminals and no windows left; exiting");
            return Turn::Exit;
        }
        if self.nobody_came() {
            tracing::info!("no client came; exiting");
            return Turn::Exit;
        }
        Turn::Continue
    }

    /// `SIGTERM`: an upgrade under way ends first (its new server exits, and the terminals are this server's again;
    /// what it held is not served: nothing is written or started on the way out), then every terminal ends, the
    /// layouts kept (`end_for_restart`), and the router exits.
    pub(super) fn stop_for_restart(&mut self) -> Turn {
        self.abort_takeover_for_stop("the old server was asked to stop");
        tracing::info!("shutdown requested; ending everything, keeping the layouts");
        let fx = self.end_for_restart();
        self.apply(fx);
        Turn::Exit
    }

    /// Waits for the next message, the shutdown signal, or (with clients
    /// attached, tabs waiting for placement or terminals alive) the next
    /// timer; with none of those, the end of the wait for a first client. A
    /// connection marked overflowed after this turn's detach point makes the
    /// next turn a timer turn at once, without waiting or taking a message,
    /// so its point lets that connection go before any message is handled.
    ///
    /// What an aborted upgrade replays comes before the inbox, one message a
    /// turn (see `takeover`).
    ///
    /// A closed inbox cannot happen (the router holds senders of its own
    /// inbox); it takes the shutdown path.
    pub(super) fn next(&mut self, next_poll: Instant) -> Wake {
        // Not a `select!`: it takes a ready message as readily as a ready
        // timer, and that message would be handled before the point.
        if self.connections.has_overflowed() {
            return Wake::Timeout;
        }
        if let Some(m) = self.takeover.next_replayed() {
            return Wake::Msg(m);
        }
        if self.starts.shutdown {
            return Wake::Shutdown;
        }
        if let Some(m) = self.starts.deferred.pop_front() {
            return Wake::Msg(m);
        }
        let until = if self.starts.ready() {
            Some(self.now.at)
        } else if self.idle() {
            self.no_client_wait()
        } else {
            Some(self.next_wake(next_poll))
        };
        if self.messages.question_ends().next().is_some() {
            return self.next_or_question_end(until);
        }
        let Some(until) = until else {
            return select! {
                recv(self.rx) -> m => m.map_or(Wake::Shutdown, Wake::Msg),
                recv(self.shutdown) -> s => s.map_or(Wake::ShutdownGone, |()| Wake::Shutdown),
                recv(self.live) -> s => s.map_or(Wake::LiveGone, Wake::Live),
            };
        };
        select! {
            recv(self.rx) -> m => m.map_or(Wake::Shutdown, Wake::Msg),
            recv(self.shutdown) -> s => s.map_or(Wake::ShutdownGone, |()| Wake::Shutdown),
            recv(self.live) -> s => s.map_or(Wake::LiveGone, Wake::Live),
            // A timer channel, so the wait reads no clock of its own.
            recv(at(until)) -> _ => Wake::Timeout,
        }
    }

    /// The wait of [`next`](Self::next) while an agent asks its user a question: it ends too when the connection of one
    /// does, and that turn withdraws it.
    fn next_or_question_end(&self, until: Option<Instant>) -> Wake {
        let ends: Vec<_> = self.messages.question_ends().collect();
        let mut wait = Select::new();
        let rx = wait.recv(&self.rx);
        let shutdown = wait.recv(&self.shutdown);
        let live = wait.recv(&self.live);
        let first_end = live + 1;
        for end in &ends {
            wait.recv(end);
        }
        let ready = match until {
            None => wait.select(),
            Some(until) => match wait.select_deadline(until) {
                Ok(ready) => ready,
                Err(_) => return Wake::Timeout,
            },
        };
        match ready.index() {
            i if i == rx => ready.recv(&self.rx).map_or(Wake::Shutdown, Wake::Msg),
            i if i == shutdown => ready
                .recv(&self.shutdown)
                .map_or(Wake::ShutdownGone, |()| Wake::Shutdown),
            i if i == live => ready.recv(&self.live).map_or(Wake::LiveGone, Wake::Live),
            i => {
                // It never holds a message: it only disconnects.
                let _ = ready.recv(ends[i - first_end]);
                Wake::Timeout
            }
        }
    }

    /// Nothing for the router to wake for but a message, the shutdown or the
    /// wait for a first client: no window, no tab waiting for placement, no
    /// terminal, no save, no notice to an agent, no Overview waiting for its interval, no upgrade
    /// waiting on the new server and no wait for the relaunched windows.
    pub(super) fn idle(&self) -> bool {
        !self.connections.has_windows()
            && self.starts.pending.is_empty()
            && self.placement.is_empty()
            && self.terminals.is_empty()
            && self.layouts.deadline().is_none()
            && self.overview.deadline().is_none()
            && self.takeover.deadline().is_none()
            && self.messages_deadline().is_none()
            && self.reattach.is_none()
    }
}
