//! The older server's side of an upgrade (see `takeover`): the keeper's request, the pause, the state part handed
//! to the takeover thread, then `Ready` (relaunch, release, `Released`) or an abort.

use std::convert::Infallible;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{RecvTimeoutError, bounded};
use jetty_core::TerminalId;
use jetty_platform::SeqStream;
use jetty_platform::launch::{LaunchTarget, args};
use jetty_protocol::{ServerMsg, WirePath, WireText, WireVec};
use jetty_pty::PAUSE_WAIT;

use super::peer;
use super::{Handoff, RELEASED_WAIT, TakeoverState};
use crate::listener::Listening;
use crate::persist::STORE_WAIT;
use crate::router::{Connection, Router};

/// How often the wait for the writers looks again (see `Router::wait_for_writers`).
const WRITER_POLL: Duration = Duration::from_millis(10);

impl Router {
    /// The keeper asks this server to hand itself over on `channel`, its windows relaunching as `client`: checks it
    /// can and that no re-run waits to be typed, tells every window `Upgrading` (so each shows the overlay while this
    /// turn blocks), writes the mouse releases owed, waits for every writer to have written its input, pauses every
    /// terminal, waits for the writers again (a reply queued while a reader parked), holds the layout saver after one
    /// save and starts the takeover thread. Both writer waits share one `PAUSE_WAIT` deadline, so the turn blocks at
    /// most twice that with the pause. Anything that fails before the thread runs is an abort.
    pub(super) fn begin_takeover(&mut self, client: Vec<u8>, channel: SeqStream) {
        if self.takeover.state != TakeoverState::Idle || self.ending {
            // The keeper runs one upgrade at a time; dropping the channel tells the new server.
            tracing::warn!(
                "an upgrade was asked while one runs, or while the server ends; refused"
            );
            return;
        }
        tracing::info!("the keeper asks this server to hand itself to a newer build");
        let codec = self
            .takeover
            .codec
            .clone()
            .ok_or("this server cannot write its layouts as bytes");
        let ready = exe_of(client).and_then(|exe| Ok((exe, codec?, self.handover_fds()?)));
        let (exe, codec, fds) = match ready {
            Ok(ready) => ready,
            Err(why) => return self.tell_aborted(&why),
        };
        // A re-run is typed only once the upgrade ended, and this server exits on success without carrying it.
        if let Some(t) = self.terminals.first_rerun() {
            let why = format!(
                "terminal {} has a command still to type; try again in a moment",
                t.get()
            );
            return self.tell_aborted(&why);
        }
        self.connections.tell_windows(&ServerMsg::Upgrading);
        // Written now, before the writers are waited for; from the next turn on, none is (see `router::input`).
        self.release_lost_presses();
        let deadline = self.now.at + PAUSE_WAIT;
        if let Err(why) = self.wait_for_writers(deadline) {
            return self.tell_aborted(&why);
        }
        let paused = match self.pause_all() {
            Ok(paused) => paused,
            Err(why) => return self.tell_aborted(&why),
        };
        if let Err(why) = self.wait_for_writers(deadline) {
            self.resume(&paused);
            return self.tell_aborted(&why);
        }
        let layout = self.model.saved_layout();
        self.layouts.hold(&layout);
        self.persist.save_layout(layout.clone());
        let saved = self.persist.flushed();
        let mut screens: Vec<_> = paused
            .iter()
            .filter_map(|&t| Some((t, self.terminals.get(t)?.shared().clone())))
            .collect();
        screens.sort_unstable_by_key(|(t, _)| *t);
        let out = peer::Outgoing {
            layout: codec.encode(&layout),
            screens,
            fds,
            saved,
            save_wait: STORE_WAIT,
        };
        self.takeover.last_id += 1;
        let id = self.takeover.last_id;
        let channel = Arc::new(channel);
        let thread = match peer::spawn(id, Arc::clone(&channel), out, self.takeover.tx.clone()) {
            Ok(thread) => thread,
            Err(e) => {
                self.resume(&paused);
                self.layouts.unhold(self.now.at);
                return self.tell_aborted(&format!("the takeover thread did not start: {e}"));
            }
        };
        self.takeover.current = Some(Handoff {
            id,
            exe,
            channel,
            deadline: self.now.at + self.intervals.takeover_wait,
            paused,
            thread,
        });
        self.takeover.state = TakeoverState::Paused;
    }

    /// Whether this server could hand itself over now: what [`begin_takeover`](Self::begin_takeover) checks before
    /// it pauses anything (a layout codec, and copies of the listeners and the locks).
    pub(super) fn can_hand_over(&self) -> bool {
        self.takeover.codec.is_some() && self.handover_fds().is_ok()
    }

    /// Copies of what the new server takes besides the terminals: the `server.sock` listener, the `hooks.sock`
    /// listener, `server.lock` and `state.lock`, in that order. `Err` says which this server cannot hand over.
    fn handover_fds(&self) -> Result<[OwnedFd; 4], String> {
        let copy = |what: &str, fd: std::io::Result<OwnedFd>| {
            fd.map_err(|e| format!("could not copy the {what}: {e}"))
        };
        let listener = self
            .listening
            .as_ref()
            .and_then(Listening::listener_fd)
            .ok_or("this server is not listening")?;
        let listener = copy("server socket", listener.try_clone_to_owned())?;
        let hooks = self
            .agents
            .copy_hook_listener()
            .ok_or("this server has no hook socket to hand over")?;
        let locks = self
            .takeover
            .locks
            .as_ref()
            .ok_or("this server's locks cannot be handed over")?;
        let server = copy("server lock", locks.server.try_clone())?;
        let state = copy("state lock", locks.state.try_clone())?;
        Ok([listener, hooks, server, state])
    }

    /// Pauses every terminal at once, each on its own scoped thread, so the slowest bounds the wait (`PAUSE_WAIT`),
    /// not their sum. A pause never runs under a terminal's lock: a reader parsing its batch takes that lock before
    /// it parks. If one fails, those paused are resumed. The terminals paused, in no order.
    fn pause_all(&self) -> Result<Vec<TerminalId>, String> {
        let (paused, failed) = thread::scope(|s| {
            let pausing: Vec<_> = self
                .terminals
                .iter()
                .map(|(t, io)| {
                    let spawned = thread::Builder::new()
                        .name(format!("jetty-pause-{}", t.get()))
                        .spawn_scoped(s, move || io.pause());
                    (t, spawned)
                })
                .collect();
            let (mut paused, mut failed) = (Vec::new(), Vec::new());
            for (t, spawned) in pausing {
                let outcome = match spawned {
                    Ok(handle) => match handle.join() {
                        Ok(Ok(())) => Ok(()),
                        Ok(Err(e)) => Err(e.to_string()),
                        Err(_) => Err("its pause panicked".to_owned()),
                    },
                    Err(e) => Err(format!("no thread to pause it: {e}")),
                };
                match outcome {
                    Ok(()) => paused.push(t),
                    Err(why) => failed.push((t, why)),
                }
            }
            (paused, failed)
        });
        if let Some((t, why)) = failed.first() {
            self.resume(&paused);
            return Err(format!("terminal {} did not pause ({why})", t.get()));
        }
        Ok(paused)
    }

    /// Waits until no terminal holds input its program has not taken (`TerminalIo::input_waiting`), until
    /// `deadline` for them all: what waits in a writer is lost when this server exits, while what the PTY took waits
    /// there for the program. No more input comes meanwhile: this turn runs, and from the next on the windows' input
    /// is dropped and the re-runs wait. `Err` names a terminal still waiting at the deadline: its program is not
    /// reading (busy, stopped, or blocked writing to a paused reader) and more is queued than the PTY holds.
    fn wait_for_writers(&self, deadline: Instant) -> Result<(), String> {
        loop {
            let Some(t) = self
                .terminals
                .iter()
                .find_map(|(t, io)| io.input_waiting().then_some(t))
            else {
                return Ok(());
            };
            if Instant::now() >= deadline {
                return Err(format!("terminal {} has input it has not read", t.get()));
            }
            thread::sleep(WRITER_POLL);
        }
    }

    /// Resumes the readers of `paused`.
    fn resume(&self, paused: &[TerminalId]) {
        for t in paused {
            if let Some(io) = self.terminals.get(*t) {
                io.resume();
            }
        }
    }

    /// The current stage's bound passed before `Ready`: an abort.
    pub(in crate::router) fn expire_takeover(&mut self) {
        if self.takeover.deadline().is_some_and(|d| self.now.at >= d) {
            let wait = self.intervals.takeover_wait;
            self.abort_takeover(&format!("the new server did not answer within {wait:?}"));
        }
    }

    /// The upgrade does not happen, `why`: the channel is shut down (the new server exits), the readers resume, the
    /// saver goes on, the windows that waited attach, the tabs that waited are placed, and every window is told
    /// `UpgradeAborted`. Nothing when no
    /// handoff runs, or once it handed over.
    pub(in crate::router) fn abort_takeover(&mut self, why: &str) {
        if !self.takeover.is_active() {
            return;
        }
        self.takeover.state = TakeoverState::Idle;
        let Some(handoff) = self.takeover.current.take() else {
            return;
        };
        // Already shut by the peer is fine: the thread ends either way.
        let _ = handoff.channel.shutdown(std::net::Shutdown::Both);
        self.resume(&handoff.paused);
        self.layouts.unhold(self.now.at);
        self.tell_aborted(why);
        for link in std::mem::take(&mut self.takeover.waiting) {
            self.attach(link);
        }
        // Those whose lookup was not answered are placed by their deadline, from the next turn on.
        for (p, ctx) in std::mem::take(&mut self.takeover.placements) {
            self.place_tab(p, Some(ctx));
        }
    }

    /// Tells every window the upgrade did not happen, `why`.
    fn tell_aborted(&mut self, why: &str) {
        tracing::warn!(why, "the upgrade did not happen; serving on");
        let text = format!(
            "The upgrade to the new build did not finish ({why}). This window and its terminals stay with the \
             build they run on."
        );
        self.connections.tell_windows(&ServerMsg::UpgradeAborted {
            text: WireText::cut(text),
        });
    }

    /// `Ready` came: stops the listeners with their socket files kept, cuts the windows that waited (they reach the
    /// new server), then relaunches every window as the new build, gives them `RELAUNCH_FLUSH` to read it, and has
    /// the thread send `Released` (bounded). The router ends after this turn.
    pub(super) fn release_to_new_server(&mut self, kept_layout: bool) {
        let Some(handoff) = self.takeover.current.take() else {
            return;
        };
        self.takeover.state = TakeoverState::Released;
        tracing::info!(kept_layout, "the new server is ready; handing over");
        // Listening stops first: a window that relaunches from here on waits in the socket's queue for the new
        // server, which holds a copy of it, and is never welcomed here in this build's protocol. This process's
        // copies close here; the socket files stay for the new server.
        if let Some(listening) = self.listening.take() {
            drop(listening.release());
        }
        drop(self.agents.release_hooks());
        for link in std::mem::take(&mut self.takeover.waiting) {
            link.hangup.shutdown();
        }
        self.relaunch_windows(&handoff.exe, kept_layout);
        self.flush_relaunches();
        let _ = handoff.thread.release.send(());
        match handoff.thread.released.recv_timeout(RELEASED_WAIT) {
            Ok(true) => tracing::info!("handed over to the new build's server"),
            Ok(false) | Err(_) => {
                tracing::warn!(
                    "Released may not have reached the new server; exiting all the same"
                );
            }
        }
    }

    /// Sends every window `Relaunch` as its last message: `exe` with `--attach-workspace <id>` for a window with a
    /// workspace, `--overview` for one without. When the new server did not keep the layout (it put the terminals in
    /// a workspace of its own), every window opens the Overview, where they are.
    fn relaunch_windows(&mut self, exe: &WirePath, kept_layout: bool) {
        for w in self.connections.every_id(Connection::is_window) {
            let Some(c) = self.connections.remove(w) else {
                continue;
            };
            let target = match c.shows() {
                Some(s) if kept_layout => LaunchTarget::Workspace(s.workspace.get()),
                Some(_) | None => LaunchTarget::Overview {
                    confirm_quit_all: false,
                },
            };
            let args = WireVec::cut(args(&target).into_iter().map(WireText::cut).collect());
            let msg = ServerMsg::Relaunch {
                exe: exe.clone(),
                args,
            };
            self.connections.close(w, c.link, msg);
        }
    }

    /// Waits at most `Intervals::relaunch_flush` for the windows' sessions to have written their last message.
    fn flush_relaunches(&mut self) {
        let sessions = self.connections.take_closing();
        let (ended_tx, ended) = bounded::<Infallible>(0);
        let joining = thread::Builder::new()
            .name("jetty-relaunch".into())
            .spawn(move || {
                let _ended = ended_tx;
                for session in sessions {
                    let _ = session.join();
                }
            });
        if let Err(e) = joining {
            tracing::warn!(error = %e, "could not wait for the windows' relaunch");
            return;
        }
        let wait = self.intervals.relaunch_flush;
        match ended.recv_timeout(wait) {
            Ok(never) => match never {},
            Err(RecvTimeoutError::Disconnected) => {}
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!(?wait, "a window did not read its relaunch in time");
            }
        }
    }
}

/// The newer client program from the keeper's `client` bytes, as a window's relaunch carries it.
pub(super) fn exe_of(client: Vec<u8>) -> Result<WirePath, String> {
    String::from_utf8(client)
        .ok()
        .and_then(WirePath::new)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| "the new client's path cannot be carried to the windows".to_owned())
}
