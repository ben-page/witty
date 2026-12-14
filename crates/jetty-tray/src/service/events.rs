//! The loop's run: what `select!` waits on, the order the ready events are taken in, and the pause timer that
//! follows the policy's pause end.

use std::time::{Duration, Instant, SystemTime};

use crossbeam_channel::{Receiver, TryRecvError, never, select};

use super::worker::NoteDone;
use super::{Ended, Event, Inputs, Loop, Next, PAUSE_RECHECK};
use crate::launch::Launcher;
use crate::model::NotificationEvent;
use crate::ports::ConfigWriter;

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
        let Inputs {
            server,
            mut tray,
            mut settings,
            mut enabled,
            mut check,
            bus_closed,
            mut settings_errors,
        } = inputs;
        let (mut done, mut notes) = self.listening();
        // The pause's end the timer is armed for, and the timer (`never()` when unarmed).
        let (mut armed, mut wake) = (None, never());
        loop {
            // Whatever changed the pause since the last event (the menu, a resume), the timer follows it here.
            self.arm_pause_timer(&mut armed, &mut wake, clock);
            // First, whatever else is ready: a lost bus must reach the server as a failed exit, not as a goodbye.
            if bus_closed.try_recv() == Err(TryRecvError::Disconnected) {
                return Self::bus_lost();
            }
            let mut event = Some(select! {
                recv(bus_closed) -> _ => return Self::bus_lost(),
                recv(server) -> m => {
                    let Ok(m) = m else {
                        tracing::info!("the server connection ended");
                        return Ended::ServerGone;
                    };
                    Event::Server(m)
                },
                recv(notes) -> e => {
                    let Ok(e) = e else { notes = never(); continue; };
                    Event::Note(e)
                },
                recv(tray) -> e => {
                    let Ok(e) = e else { tray = never(); continue; };
                    Event::Tray(e)
                },
                recv(check) -> c => {
                    let Ok(c) = c else { check = never(); continue; };
                    Event::Check(c)
                },
                recv(done) -> d => {
                    let Ok(d) = d else { done = never(); continue; };
                    Event::Done(d)
                },
                recv(settings_errors) -> e => {
                    let Ok(e) = e else { settings_errors = never(); continue; };
                    Event::SettingsErrors(e)
                },
                recv(enabled) -> e => {
                    let Ok(e) = e else { enabled = never(); continue; };
                    Event::Enabled(e)
                },
                recv(wake) -> w => {
                    wake = never();
                    if w.is_err() { continue; }
                    armed = None;
                    Event::PauseEnds
                },
                recv(settings) -> s => {
                    match s {
                        Ok(s) => self.settings = s,
                        Err(_) => settings = never(),
                    }
                    continue;
                },
            });
            #[cfg(test)]
            if let (Some(hook), Some(e)) = (self.after_select.as_mut(), event.as_ref()) {
                hook(e);
            }
            if bus_closed.try_recv() == Err(TryRecvError::Disconnected) {
                return Self::bus_lost();
            }
            self.end_pause_if_due();
            // Whatever arrived before this event applies first: a settings reload, an enable change, and the
            // worker's results (an id the event may refer to).
            for s in settings.try_iter() {
                self.settings = s;
            }
            // So does a pending enable change: a notifier the user just turned on exists before the event that
            // needs it. Only the last value counts. An enable change is never handled before the check above: a
            // goodbye it says must not beat a lost bus.
            let taken = match event.take_if(|v| matches!(v, Event::Enabled(_))) {
                Some(Event::Enabled(e)) => Some(e),
                _ => None,
            };
            if let Some(e) = enabled.try_iter().last().or(taken) {
                // A worker result this iteration already took from its channel is applied before the change: it
                // is nowhere else once the loop stops, and the withdrawal below closes what it reports.
                if let Some(Event::Done(d)) = event.take_if(|v| matches!(v, Event::Done(_))) {
                    self.worker_done(d, clock());
                }
                if let Next::Stop(why) = self.follow(e, clock()) {
                    return why;
                }
                (done, notes) = self.listening();
            }
            let now = clock();
            if !matches!(event, Some(Event::Done(_))) {
                for d in done.try_iter().collect::<Vec<_>>() {
                    self.worker_done(d, now);
                }
            }
            if let Some(event) = event
                && let Next::Stop(why) = self.handle(event, now)
            {
                return why;
            }
        }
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
