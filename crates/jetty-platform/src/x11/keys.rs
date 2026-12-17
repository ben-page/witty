//! The X11 key tap ([`X11KeyTap`]): what the toolkit drops from the keyboard (keypad keys, the main keys that are
//! their twins, and the Super, Hyper, Meta and lock modifiers), read from a connection of the tap's own to the X
//! server, never the toolkit's and never the raise's.
//!
//! On that connection the tap selects core `KeyPress`, `KeyRelease` and focus events on the window: each client has
//! its own event mask on a window, so the toolkit's own key events still arrive (XI2 key events would take them:
//! the server skips the core event of a key a client took as an XI2 event). With XKB's detectable autorepeat for
//! this client, a held key sends presses only, and a press of a code already held is a repeat that makes no record
//! (without it, each autorepeat is a release and a press).
//! A key event is named by its keysym in XKB's own keymap ([`XkbMap`], read with `GetMap` and resolved in Rust) at
//! the event's own state, which carries the keyboard group, so a layout switch needs no read; a new keymap is read
//! again. A record takes its modifiers from its event's own state; only `mods_now` follows XKB's `StateNotify`.
//! Naming and logging follow the port's one rule ([`record`]): a keypad record is logged at `trace` only, and a main
//! twin's record never is (it can be a digit of a password).
//!
//! Records and the toolkit's events come on two connections, matched by key and order. Measured 2026-12-15 on Xvfb: the
//! tap's event was there when the toolkit's client woke in 2,000 of 2,000 presses, and read in 4 µs at most; a record
//! that comes a frame late is still matched to its own event by the client. NOT MEASURED over a network. A window
//! manager's key grab gives the tap `FocusOut` (mode Grab), then `FocusIn` (Ungrab), and no key.
//!
//! The window thread never waits on the X server. A helper thread (`helper`) connects, sets the tap up and reads
//! each new keymap, every wait ended by [`KEYS_DEADLINE`]; [`X11KeyTap::pump`] takes its outcome when it is there and
//! reads only the events that have arrived. It never sends a request. A failed helper job, or a lost connection, is
//! tried again on the raise's backoff (`plan`); a refusal for good (no XKB, no detectable autorepeat, the window
//! gone) ends the tries for the tap's life.
//!
//! Events wait for a frame. `StateNotify` is server-wide (a modifier typed in any program sends one), so while the
//! window gets no frames they queue on our socket, and past its buffer the X server keeps them in its memory for us.
//! Measured on Xvfb: 400,000 Shift toggles, 12.8 MB, held by the server and read back in 31 ms, about 0.6 ms per
//! pump of 8192 events; typing in other programs makes about 230 KB an hour. One `poll_for_event` with x11rb's queue
//! empty reads everything readable on the socket into that queue at once (it reads until the socket would block,
//! never waiting); the pump then takes at most [`MAX_EVENTS_PER_PUMP`] from it and leaves the rest for the next.
//! So after a long stretch with no frames, the first frames read a backlog: the modifiers it has read are not the
//! keyboard's now, and a key typed meanwhile has its record frames after its event. While a pump stops at its cap,
//! `mods_now` says it cannot tell; the client then remembers no event for a late record, and the key goes as without
//! a tap. Its record, when it comes, can still tag a later press of that key or its twin.
//!
//! Modules: `helper` is the helper thread's I/O; `plan` the pure schedule of its jobs; `tests` the tap on events and
//! keymaps built by hand, and against fake servers; `xvfb_tests` (ignored: it needs Xvfb, `setxkbmap` and XTEST) the
//! tap on a private Xvfb, on the test desk `desk`: a client that plays the toolkit, and keys injected by XTEST.

#[cfg(test)]
mod desk;
mod helper;
mod plan;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod xvfb_tests;

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, TryRecvError};
use x11rb::connection::Connection as _;
use x11rb::errors::ConnectionError;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{KeyButMask, Window};
use x11rb::rust_connection::RustConnection;

#[cfg(all(test, feature = "wayland"))]
pub(super) use self::helper::read_map;
use self::helper::{Done, Failure, Outcome};
use self::plan::{Job, Plan};
use super::bounded::{BoundedStream, Target};
use super::keymap::{XkbMap, mask_bits};
use super::x11_error;
use crate::PlatformError;
use crate::keys::queue::RecordQueue;
use crate::keys::record::record;
use crate::keys::{HeldKeys, KeyAction, KeyMods, KeyRecord, KeyTap};

/// How long one helper job may take, every wait together: the connect and the setup's five round trips (the
/// connection setup, XKB's opcode, its version, detectable autorepeat, then the selections and reads together), or
/// one keymap read. A local server answers in a millisecond; over `ssh -Y` each round trip is the link's.
pub(super) const KEYS_DEADLINE: Duration = Duration::from_secs(5);

/// The most events one [`X11KeyTap::pump`] reads (about 1 ms of them); the rest wait for the next, and `mods_now`
/// cannot tell until a pump reads fewer.
const MAX_EVENTS_PER_PUMP: usize = 8192;

/// What an event asks of the tap beyond its own state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Needs {
    /// Nothing.
    Nothing,
    /// The keymap changed: read it again.
    KeymapRead,
}

/// A window's key tap on X11. Made on the window's thread and pumped there once per frame; it never blocks it.
pub(super) struct X11KeyTap {
    /// Where its connections go.
    target: Arc<Target>,
    /// The window whose key events it reads.
    window: Window,
    /// Each helper job's deadline.
    deadline: Duration,
    /// The tap's connection, once a helper set it up; only polled.
    conn: Option<RustConnection<BoundedStream>>,
    /// The running helper job's outcome, to come.
    helper: Option<Receiver<Outcome>>,
    /// When to start which helper job.
    plan: Plan,
    /// The keymap; `None` while the tap is off (not connected yet, the connection lost, or the last read failed).
    map: Option<XkbMap>,
    /// The effective real modifiers, from the setup and each `StateNotify`.
    real: u8,
    /// The keys whose press was recorded and whose release has not come: a release is recorded under the key its
    /// press was named, and a press of a held code is an autorepeat. One for the core keyboard, into which the server
    /// merges every keyboard. Forgotten on focus out and when the tap goes off.
    held: HeldKeys,
    /// The records not yet drained.
    queue: RecordQueue,
    /// Whether the tap warned that it is off, since it was last on: it warns once.
    warned: bool,
    /// Whether the last pump stopped at [`MAX_EVENTS_PER_PUMP`] with more events to read, perhaps: the modifiers it
    /// has are then a backlog's, not the keyboard's now.
    behind: bool,
    /// The keymap reads that replaced the map, for the tests that count them.
    #[cfg(test)]
    reads: usize,
}

impl X11KeyTap {
    /// The tap of `window` on the X server at `target`. Starts its helper thread's first connect and returns at once;
    /// keys typed before the connection is ready make no record.
    pub(super) fn new(target: Target, window: Window) -> Self {
        let mut tap = Self::idle(target, window, KEYS_DEADLINE);
        tap.start(Instant::now());
        tap
    }

    /// The tap of `window` on `target`, with `deadline` for each helper job and none started yet.
    pub(super) fn idle(target: Target, window: Window, deadline: Duration) -> Self {
        Self {
            target: Arc::new(target),
            window,
            deadline,
            conn: None,
            helper: None,
            plan: Plan::default(),
            map: None,
            real: 0,
            held: HeldKeys::default(),
            queue: RecordQueue::default(),
            warned: false,
            behind: false,
            #[cfg(test)]
            reads: 0,
        }
    }

    /// Once per frame, at `now` on the backoff's clock: takes the helper's outcome if it is there; reads at most
    /// [`MAX_EVENTS_PER_PUMP`] events that have arrived; and starts a helper job if one is needed, none runs and the
    /// backoff allows it. Never waits and never sends a request.
    pub(super) fn pump(&mut self, now: Instant) {
        self.take_outcome(now);
        if let Some(conn) = self.conn.take() {
            match self.read_events(|| conn.poll_for_event()) {
                Ok(()) => self.conn = Some(conn),
                Err(e) => self.lose(now, &x11_error("key events", &e)),
            }
        }
        self.start(now);
    }

    /// Takes events from `poll` until it has none, or [`MAX_EVENTS_PER_PUMP`] of them; the tap is then behind, since
    /// more may wait. Stops at `poll`'s first error.
    fn read_events(
        &mut self,
        mut poll: impl FnMut() -> Result<Option<Event>, ConnectionError>,
    ) -> Result<(), ConnectionError> {
        self.behind = false;
        for _ in 0..MAX_EVENTS_PER_PUMP {
            match poll()? {
                Some(event) => self.take_event(&event),
                None => return Ok(()),
            }
        }
        self.behind = true;
        Ok(())
    }

    /// One event on the tap's connection: [`event`](Self::event), then a keymap read planned if it needs one.
    fn take_event(&mut self, event: &Event) {
        if self.event(event) == Needs::KeymapRead {
            self.plan.changed();
        }
    }

    /// One event on the tap's connection. Pure: it changes the tap's state and queue, and says what else it needs.
    ///
    /// A press makes a record when the tap is on and the key's keysym at the event's state is a keypad keysym, named
    /// by it, or else when its code is a keypad key's main twin, named by that; never for a code already held (an
    /// autorepeat). A release makes one only for a recorded press, named as that press was. Both carry the
    /// modifiers of the event's own state. A focus out forgets the held keys; a `StateNotify` gives the modifiers;
    /// a new keyboard or a changed keymap needs a read.
    fn event(&mut self, event: &Event) -> Needs {
        match event {
            Event::KeyPress(e) => self.key(e.detail, e.state, KeyAction::Press),
            Event::KeyRelease(e) => self.key(e.detail, e.state, KeyAction::Release),
            Event::FocusOut(_) => self.held.clear(),
            Event::XkbStateNotify(e) => self.real = mask_bits(e.mods),
            Event::XkbNewKeyboardNotify(_) | Event::XkbMapNotify(_) => return Needs::KeymapRead,
            _ => {}
        }
        Needs::Nothing
    }

    /// A key event with X keycode `keycode` in the core state `state`: a record by the port's rule ([`record`]),
    /// with the modifiers of the event's own state.
    fn key(&mut self, keycode: u8, state: KeyButMask, action: KeyAction) {
        let Some(map) = self.map.as_ref() else {
            return;
        };
        // X keycodes are evdev codes plus 8, as on Wayland.
        let Some(code) = keycode.checked_sub(8).map(u32::from) else {
            return;
        };
        let state = u16::from(state);
        let keysym = (action == KeyAction::Press).then(|| map.keysym(keycode, state));
        let mods = map.mods(state.to_le_bytes()[0]);
        if let Some(record) = record(&mut self.held, code, action, keysym, mods) {
            self.queue.push(record);
        }
    }

    /// Takes the running helper job's outcome, if it has come.
    fn take_outcome(&mut self, now: Instant) {
        let Some(helper) = self.helper.as_ref() else {
            return;
        };
        let outcome = match helper.try_recv() {
            Ok(outcome) => outcome,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(Failure::from(PlatformError::X11 {
                context: "key tap",
                message: "its helper thread ended without an outcome".to_owned(),
            })),
        };
        self.helper = None;
        self.finished(outcome, now);
    }

    /// The running helper job ended at `now` with `outcome`: a connection set up turns the tap on, a keymap read
    /// replaces the map (the old one served until now), a failure turns the tap off until a try succeeds, and a
    /// lasting one for the tap's life.
    fn finished(&mut self, outcome: Outcome, now: Instant) {
        let job = self.plan.running();
        if !self.plan.ended(outcome.is_ok(), now) {
            return;
        }
        match outcome {
            Ok(Done::Connected(connected)) => {
                // Nothing on the window thread waits on it: a wait from now on would end at once.
                connected.conn.stream().bound(Instant::now());
                self.conn = Some(connected.conn);
                self.map = Some(connected.map);
                self.real = connected.real;
                self.on("connected");
            }
            Ok(Done::Read(map)) => {
                // A usable keymap keeps the held presses: their releases still follow.
                self.map = Some(map);
                #[cfg(test)]
                {
                    self.reads += 1;
                }
                self.on("read the new keymap");
            }
            Err(failure) => {
                let what = match (job, failure.lasting) {
                    (_, true) => "the X server or the window refused it for good",
                    (Some(Job::Read), false) => "its keymap cannot be read",
                    _ => "it cannot set up its connection to the X server",
                };
                if failure.lasting {
                    self.conn = None;
                    self.plan.refuse();
                }
                self.off(what, &failure.error);
            }
        }
    }

    /// The connection failed at `now`: it goes, the held keys with it, and the backoff starts. The queue stays: its
    /// records are of events that happened (the releases among them end presses already drained), as on Wayland.
    fn lose(&mut self, now: Instant, why: &PlatformError) {
        self.conn = None;
        self.plan.lost(now);
        self.off("its connection to the X server was lost", why);
    }

    /// The tap is off: no map, no held key. Warns once until it is on again.
    fn off(&mut self, what: &str, why: &PlatformError) {
        self.map = None;
        self.held.clear();
        if self.warned {
            tracing::debug!(reason = %why, "the X11 key tap is still off: {what}");
        } else {
            self.warned = true;
            tracing::warn!(reason = %why, "the X11 key tap is off, so keypad keys type as main keys: {what}");
        }
    }

    /// The tap is on.
    fn on(&mut self, what: &str) {
        self.warned = false;
        tracing::debug!("the X11 key tap is on: {what}");
    }

    /// Starts the helper job the plan says is due at `now`, if any: none while one runs.
    fn start(&mut self, now: Instant) {
        let Some(job) = self.plan.next(now) else {
            return;
        };
        match helper::spawn(job, Arc::clone(&self.target), self.window, self.deadline) {
            Ok(rx) => self.helper = Some(rx),
            Err(e) => {
                self.plan.ended(false, now);
                tracing::debug!(error = %e, "could not start the X11 key tap's helper thread");
            }
        }
    }
}

impl KeyTap for X11KeyTap {
    fn drain(&mut self, out: &mut Vec<KeyRecord>) {
        self.queue.drain_into(out);
    }

    /// The modifiers of the core keyboard's state, while the connection and its keymap are there and the last pump
    /// read every event that had arrived; `None` while it is behind, as its modifiers are then a backlog's. Unlike
    /// the Wayland tap's, they do not depend on focus: the client asks only while the window has the keyboard.
    fn mods_now(&self) -> Option<KeyMods> {
        if self.behind {
            return None;
        }
        self.map.as_ref().map(|map| map.mods(self.real))
    }
}
