//! The loop's run: what `select!` waits on, the order the ready events are taken in, and the pause timer that
//! follows the policy's pause end.

use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Receiver, TryRecvError, never, select};

use super::worker::NoteDone;
use super::{Ended, Event, Inputs, Loop, Next, PAUSE_RECHECK};
use crate::launch::Launcher;
use crate::model::NotificationEvent;
use crate::ports::ConfigWriter;

/// What [`Loop::serve_events`] waits on: the inputs, the current notification worker's channels and the pause
/// timer.
struct Wait {
    inputs: Inputs,
    done: Receiver<NoteDone>,
    notes: Receiver<NotificationEvent>,
    /// The pause end the timer is armed for.
    armed: Option<SystemTime>,
    /// The pause timer's channel (`never()` when unarmed).
    wake: Receiver<Instant>,
}

/// What [`Loop::wait_for_event`] found.
enum Waited {
    Event(Event),
    /// Nothing to handle: a channel closed, the timer woke too early or a settings reload was applied.
    Again,
    End(Ended),
}

impl<L: Launcher, W: ConfigWriter> Loop<'_, L, W> {
    /// Runs the loop; unless the bus was lost, it then withdraws the notifications on screen and waits for the
    /// notification workers, the current one and those the settings retired, all within `exit_wait`. Returns
    /// why it ended and the deadline of that wait.
    pub(super) fn serve(
        &mut self,
        inputs: Inputs,
        clock: &dyn Fn() -> Instant,
    ) -> (Ended, Instant) {
        let ended = self.serve_events(inputs, clock);
        let deadline = Instant::now() + self.exit_wait;
        if ended != Ended::BusLost {
            self.withdraw_notes(clock());
            for worker in self.retired.drain(..) {
                worker.finish(deadline.saturating_duration_since(Instant::now()));
            }
        }
        (ended, deadline)
    }

    /// What the loop listens to from the current notification worker: its results and its client's events.
    pub(super) fn listening(&self) -> (Receiver<NoteDone>, Receiver<NotificationEvent>) {
        self.notes.as_ref().map_or_else(
            || (never(), never()),
            |w| (w.done.clone(), w.events.clone()),
        )
    }

    fn serve_events(&mut self, inputs: Inputs, clock: &dyn Fn() -> Instant) -> Ended {
        let (done, notes) = self.listening();
        let mut wait = Wait {
            inputs,
            done,
            notes,
            // The pause's end the timer is armed for, and the timer (`never()` when unarmed).
            armed: None,
            wake: never(),
        };
        loop {
            // Whatever changed the pause since the last event (the menu, a resume), the timer follows it here.
            self.arm_pause_timer(&mut wait.armed, &mut wait.wake, clock);
            // First, whatever else is ready: a lost bus must reach the server as a failed exit, not as a goodbye.
            if wait.inputs.bus_closed.try_recv() == Err(TryRecvError::Disconnected) {
                return Self::bus_lost();
            }
            let mut event = match self.wait_for_event(&mut wait) {
                Waited::Event(event) => Some(event),
                Waited::Again => continue,
                Waited::End(why) => return why,
            };
            #[cfg(test)]
            if let (Some(hook), Some(e)) = (self.after_select.as_mut(), event.as_ref()) {
                hook(e);
            }
            if wait.inputs.bus_closed.try_recv() == Err(TryRecvError::Disconnected) {
                return Self::bus_lost();
            }
            self.end_pause_if_due();
            if let Some(why) = self.apply_pending(&mut event, &mut wait, clock) {
                return why;
            }
            if let Some(why) = self.dispatch(event, &wait.done, clock) {
                return why;
            }
        }
    }

    /// Waits for the next thing to react to. A closed channel is simply no longer listened to; a settings reload
    /// is applied at once.
    fn wait_for_event(&mut self, wait: &mut Wait) -> Waited {
        let Wait {
            inputs,
            done,
            notes,
            armed,
            wake,
        } = wait;
        Waited::Event(select! {
            recv(inputs.bus_closed) -> _ => return Waited::End(Self::bus_lost()),
            recv(inputs.server) -> m => {
                let Ok(m) = m else {
                    tracing::info!("the server connection ended");
                    return Waited::End(Ended::ServerGone);
                };
                Event::Server(m)
            },
            recv(notes) -> e => {
                let Ok(e) = e else { *notes = never(); return Waited::Again; };
                Event::Note(e)
            },
            recv(inputs.tray) -> e => {
                let Ok(e) = e else { inputs.tray = never(); return Waited::Again; };
                Event::Tray(e)
            },
            recv(inputs.check) -> c => {
                let Ok(c) = c else { inputs.check = never(); return Waited::Again; };
                Event::Check(c)
            },
            recv(done) -> d => {
                let Ok(d) = d else { *done = never(); return Waited::Again; };
                Event::Done(d)
            },
            recv(inputs.settings_errors) -> e => {
                let Ok(e) = e else { inputs.settings_errors = never(); return Waited::Again; };
                Event::SettingsErrors(e)
            },
            recv(inputs.enabled) -> e => {
                let Ok(e) = e else { inputs.enabled = never(); return Waited::Again; };
                Event::Enabled(e)
            },
            recv(wake) -> w => {
                *wake = never();
                if w.is_err() { return Waited::Again; }
                *armed = None;
                Event::PauseEnds
            },
            recv(inputs.settings) -> s => {
                match s {
                    Ok(s) => self.settings = s,
                    Err(_) => inputs.settings = never(),
                }
                return Waited::Again;
            },
        })
    }

    /// Applies what arrived before `event`: a settings reload, then the last enable change (which may start or
    /// retire a worker, so `listening` is re-read). `Some` ends the loop.
    fn apply_pending(
        &mut self,
        event: &mut Option<Event>,
        wait: &mut Wait,
        clock: &dyn Fn() -> Instant,
    ) -> Option<Ended> {
        // Whatever arrived before this event applies first: a settings reload, an enable change, and the
        // worker's results (an id the event may refer to).
        for s in wait.inputs.settings.try_iter() {
            self.settings = s;
        }
        // So does a pending enable change: a notifier the user just turned on exists before the event that
        // needs it. Only the last value counts. An enable change is never handled before the check above: a
        // goodbye it says must not beat a lost bus.
        let taken = match event.take_if(|v| matches!(v, Event::Enabled(_))) {
            Some(Event::Enabled(e)) => Some(e),
            _ => None,
        };
        if let Some(e) = wait.inputs.enabled.try_iter().last().or(taken) {
            // A worker result this iteration already took from its channel is applied before the change: it
            // is nowhere else once the loop stops, and the withdrawal below closes what it reports.
            if let Some(Event::Done(d)) = event.take_if(|v| matches!(v, Event::Done(_))) {
                self.worker_done(d, clock());
            }
            if let Next::Stop(why) = self.follow(e, clock()) {
                return Some(why);
            }
            (wait.done, wait.notes) = self.listening();
        }
        None
    }

    /// Takes the worker results that are ready, then handles `event`. `Some` ends the loop.
    fn dispatch(
        &mut self,
        event: Option<Event>,
        done: &Receiver<NoteDone>,
        clock: &dyn Fn() -> Instant,
    ) -> Option<Ended> {
        let now = clock();
        if !matches!(event, Some(Event::Done(_))) {
            for d in done.try_iter().collect::<Vec<_>>() {
                self.worker_done(d, now);
            }
        }
        if let Some(event) = event
            && let Next::Stop(why) = self.handle(event, now)
        {
            return Some(why);
        }
        None
    }

    /// Arms the timer for the pause's end when that differs from `armed`, the deadline `wake` fires at; with no
    /// pause, `wake` is `never()`. The timer only returns a channel: the loop never blocks on it. A fired timer is
    /// forgotten (`armed` is `None`), so a pause still running arms it again; one gone without firing is not.
    fn arm_pause_timer(
        &self,
        armed: &mut Option<SystemTime>,
        wake: &mut Receiver<Instant>,
        clock: &dyn Fn() -> Instant,
    ) {
        let ends = self.policy.pause_ends();
        if ends != *armed {
            *armed = ends;
            *wake = ends.map_or_else(never, |end| {
                let left = end.duration_since((self.wall)()).unwrap_or(Duration::ZERO);
                (self.timer)(clock() + left.min(PAUSE_RECHECK))
            });
        }
    }

    fn bus_lost() -> Ended {
        tracing::warn!(
            "the session bus connection ended; exiting so the server restarts the helper"
        );
        Ended::BusLost
    }
}
