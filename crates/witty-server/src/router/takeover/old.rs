//! The older server's side of an upgrade (see `takeover`): the keeper's request, the pause, the state part handed
//! to the takeover thread, then `Ready` (relaunch, release, `Released`); an abort is `abort`'s.

use std::convert::Infallible;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{RecvTimeoutError, bounded};
use witty_core::{TerminalId, WindowId};
use witty_platform::SeqStream;
use witty_platform::launch::{LaunchTarget, args};
use witty_protocol::{
    AttachTo, ClientMsg, ConsentAbout, ConsentChoice, HandoffRequest, LaunchSpec, ServerMsg,
    WireChars, WireName, WirePath, WireText, WireVec, WorkspaceId,
};
use witty_pty::PAUSE_WAIT;

use super::peer;
use super::{Handoff, RELEASED_WAIT, TakeoverState, server_process};
use crate::listener::Listening;
use crate::persist::STORE_WAIT;
use crate::router::messages::log_last_save;
use crate::router::{Connection, Router};

/// How long `Released` waits until the messages between agents and the user's answers about them are saved. Together
/// with the other waits before `Released` this stays well inside the time that the new server gives this one.
const MESSAGES_WAIT: Duration = Duration::from_secs(3);

/// How often the wait for the writers looks again (see `Router::wait_for_writers`).
const WRITER_POLL: Duration = Duration::from_millis(10);

/// Whether all that `msg` does is to keep agents from exchanging messages. One that allows more is not among them: the
/// user sees in the new server that it did not count, and can click again.
fn allows_less(msg: &ClientMsg) -> bool {
    matches!(
        msg,
        ClientMsg::SetPairStopped { stopped: true, .. }
            | ClientMsg::SetTerminalMessages { on: false, .. }
            | ClientMsg::SetAgentMessages { on: false, .. }
            | ClientMsg::DiscardMessage { .. }
            | ClientMsg::Consent {
                about: ConsentAbout::Messages { .. },
                choice: ConsentChoice::Never,
                ..
            }
    )
}

impl Router {
    /// The keeper asks this server to hand itself over on `channel`, its windows relaunching as `client`: checks
    /// that it can, that no re-run waits to be typed and that no agent's configuration is being changed, tells every
    /// window `Upgrading` (so each shows the overlay while this turn blocks), writes the mouse releases owed, waits for
    /// every writer to have written its input, pauses every terminal and holds the scrolls and resizes still waiting
    /// for one, waits for the writers again (a reply queued while a reader parked), holds the layout
    /// saver after one save, saves the messages between agents and starts the takeover thread. Both writer waits share
    /// one `PAUSE_WAIT` deadline, the second taking one last look a `WRITER_POLL` past it, and the pause ends by
    /// `PAUSE_WAIT` after it, so the turn blocks at most twice `PAUSE_WAIT` and one `WRITER_POLL`. Anything that fails
    /// before the thread runs is an abort, which the new server is told too.
    pub(in crate::router) fn begin_takeover(&mut self, client: Vec<u8>, channel: SeqStream) {
        let channel = Arc::new(channel);
        if self.takeover.state != TakeoverState::Idle || self.ending {
            // The keeper runs one upgrade at a time.
            tracing::warn!(
                "an upgrade was asked while one runs, or while the server ends; refused"
            );
            peer::say_abort(&channel, "another upgrade runs, or the server is ending");
            return;
        }
        if let Err(why) = self.start_takeover(client, &channel) {
            // Said before the channel closes, which tells the new server nothing of why.
            peer::say_abort(&channel, &why);
            drop(channel);
            self.tell_aborted(&why);
        }
    }

    /// [`begin_takeover`](Self::begin_takeover) for a server that is neither handing itself over nor ending. `Err` says
    /// why it refuses, every terminal running again.
    fn start_takeover(&mut self, client: Vec<u8>, channel: &Arc<SeqStream>) -> Result<(), String> {
        if self.git.busy() {
            return Err(
                "Git is still running or waiting for review. Finish or cancel it and try again."
                    .to_owned(),
            );
        }
        if !self.starts.pending.is_empty() {
            return Err("terminals are still being restored; try again in a moment".to_owned());
        }
        tracing::info!("the keeper asks this server to hand itself to a newer build");
        let codec = self
            .takeover
            .codec
            .clone()
            .ok_or("this server cannot write its layouts as bytes");
        let exe = exe_of(client)?;
        let codec = codec?;
        let fds = self.handover_fds()?;
        // A re-run is typed only once the upgrade ended, and this server exits on success without carrying it.
        if let Some(t) = self.terminals.first_rerun() {
            return Err(format!(
                "terminal {} has a command still to type; try again in a moment",
                t.get()
            ));
        }
        // The last check: from here on none begins, until `tell_aborted`.
        if !self.agents.hold_setups() {
            return Err(
                "Witty is changing the configuration of an agent for messages; try again in a moment"
                    .to_owned(),
            );
        }
        self.connections.tell_windows(&ServerMsg::Upgrading);
        // Written now, before the writers are waited for; from the next turn on, none is (see `router::input`).
        self.release_lost_presses();
        let deadline = self.now.at + PAUSE_WAIT;
        self.wait_for_writers(deadline, false)?;
        // The readers have `PAUSE_WAIT` past the writers' deadline: at least `PAUSE_WAIT` each, the writers' wait
        // having ended before it, with no clock read of their own.
        let paused = self.pause_all(deadline + PAUSE_WAIT)?;
        // Before the thread below reads a screen. Every way back is `resume`, with a message to every window after it.
        self.terminals.pause_ops();
        // The first wait or the pause may have used the deadline up: a reply queued as a reader parked still gets one
        // look after its writer had a poll's time to write it.
        if let Err(why) = self.wait_for_writers(deadline, true) {
            self.resume(&paused);
            return Err(why);
        }
        let layout = self.model.saved_layout();
        self.layouts.hold(&layout);
        self.persist.save_layout(layout.clone());
        self.save_messages();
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
            hold: self.takeover.hold.clone(),
            control: self.control.clone(),
        };
        self.takeover.last_id += 1;
        let id = self.takeover.last_id;
        let thread = match peer::spawn(
            id,
            Arc::clone(channel),
            out,
            self.takeover.tx.clone(),
            #[cfg(feature = "testing")]
            std::mem::take(&mut self.fail_takeover_spawn),
        ) {
            Ok(thread) => thread,
            Err(e) => {
                self.resume(&paused);
                self.layouts.unhold(self.now.at);
                return Err(format!("the takeover thread did not start: {e}"));
            }
        };
        self.takeover.current = Some(Handoff {
            id,
            exe,
            channel: Arc::clone(channel),
            deadline: self.now.at + self.intervals.takeover_wait,
            paused,
            thread,
        });
        self.takeover.state = TakeoverState::Paused;
        Ok(())
    }

    /// Whether this server could hand itself over now: what [`begin_takeover`](Self::begin_takeover) checks before
    /// it pauses anything (a layout codec, and copies of the listeners and the locks).
    pub(super) fn can_hand_over(&self) -> bool {
        !self.git.busy() && self.takeover.codec.is_some() && self.handover_fds().is_ok()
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

    /// Pauses every terminal at once on this thread: asks every reader to pause, then waits for each to park until
    /// `deadline`, so the slowest bounds the wait, not their sum, and no thread is started. A pause is never waited
    /// for under a terminal's lock: a reader parsing its batch takes that lock before it parks. If one fails, every
    /// terminal asked is resumed. The terminals paused, in no order.
    fn pause_all(&self, deadline: Instant) -> Result<Vec<TerminalId>, String> {
        for (_, io) in self.terminals.iter() {
            io.begin_pause();
        }
        let mut paused = Vec::new();
        for (t, io) in self.terminals.iter() {
            if let Err(e) = io.await_pause(deadline) {
                // Resuming a terminal not paused does nothing: every one asked is resumed, waited for or not.
                for (_, io) in self.terminals.iter() {
                    io.resume();
                }
                return Err(format!("terminal {} did not pause ({e})", t.get()));
            }
            paused.push(t);
        }
        Ok(paused)
    }

    /// Waits until no terminal holds input its program has not taken (`TerminalIo::input_waiting`), until
    /// `deadline` for them all: what waits in a writer is lost when this server exits, while what the PTY took waits
    /// there for the program. No more input comes meanwhile: this turn runs, and from the next on the windows' input
    /// is dropped and the re-runs wait. `Err` names a terminal still waiting at the deadline: its program is not
    /// reading (busy, stopped, or blocked writing to a paused reader) and more is queued than the PTY holds. With
    /// `last_look`, a terminal still waiting at the deadline gets one more look a `WRITER_POLL` later, with no clock
    /// read of its own.
    pub(super) fn wait_for_writers(
        &self,
        deadline: Instant,
        last_look: bool,
    ) -> Result<(), String> {
        let mut looked_last = false;
        loop {
            let Some(t) = self
                .terminals
                .iter()
                .find_map(|(t, io)| io.input_waiting().then_some(t))
            else {
                return Ok(());
            };
            // The last look reads no clock.
            let passed = looked_last || Instant::now() >= deadline;
            if passed && (looked_last || !last_look) {
                return Err(format!("terminal {} has input it has not read", t.get()));
            }
            looked_last = passed;
            thread::sleep(WRITER_POLL);
        }
    }

    /// Undoes the pause: the ops of every terminal may run again, and the readers of `paused` resume. The caller sends
    /// every window a message after it (`UpgradeAborted`, at the latest): that wakes a session asleep over an op that
    /// waited (`crate::session`), which would otherwise run only at the next event of its window.
    pub(super) fn resume(&self, paused: &[TerminalId]) {
        self.terminals.resume_ops();
        for t in paused {
            if let Some(io) = self.terminals.get(*t) {
                io.resume();
            }
        }
    }

    /// `Ready` came: stops the listeners with their socket files kept, carries out the held clicks that keep agents from
    /// exchanging messages, and has the messages between agents and the answers about them saved. Then sends every
    /// window, and every window that waited to attach, its last message ([`relaunch_windows`](Self::relaunch_windows)),
    /// gives them `RELAUNCH_FLUSH` to read it and the two saves `MESSAGES_WAIT` in all, and has the thread send
    /// `Released` (bounded). The router ends after this turn.
    pub(super) fn release_to_new_server(&mut self, kept_layout: bool) {
        let Some(handoff) = self.takeover.current.take() else {
            return;
        };
        self.takeover.state = TakeoverState::Released;
        tracing::info!(kept_layout, "the new server is ready; handing over");
        // What arrived meanwhile is the new server's to see: the windows relaunch, and it closes a program this
        // server reaped, from its pidfd. A click that keeps agents from exchanging messages counts all the same, for
        // the saves below.
        for (w, msg) in self.takeover.held.take().commands {
            if allows_less(&msg) {
                self.terminal_command(w, msg);
            }
        }
        // Listening stops first: a window that relaunches from here on waits in the socket's queue for the new
        // server, which holds a copy of it, and is never welcomed here in this build's protocol. This process's
        // copies close here; the socket files stay for the new server.
        if let Some(listening) = self.listening.take() {
            drop(listening.release());
        }
        drop(self.agents.release_hooks());
        // The control socket is closed already (see `peer`), so nothing changes the messages after this.
        let saved = self.leave_messages();
        let answers = self
            .agents
            .leave_answers(server_process(std::process::id()));
        let saved_by = Instant::now() + MESSAGES_WAIT;
        self.relaunch_windows(&handoff.exe, kept_layout);
        self.flush_relaunches();
        // The new server reads them after `Released`.
        if let Some(saved) = saved {
            log_last_save(saved.recv_deadline(saved_by));
        }
        // Without them it takes no yes of the user's for granted.
        if let Some(Err(e)) = answers.map(|saved| saved.recv_deadline(saved_by)) {
            tracing::warn!(error = %e, "the answers about agent messages were not saved in time");
        }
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

    /// Sends every window, and every window that waited to attach (during this handoff, or for the windows of the
    /// upgrade that started this server: `reattach`), its last message; a tray helper that waited is cut. With the
    /// layout kept, each is sent `Relaunch` as `exe`: `--attach-workspace <id>` for a window showing workspace `id`,
    /// `--overview` for any other served window, and for one that waited, the launch it asked for ([`waiting_args`]).
    /// Without it (the new server put the terminals in a workspace of its own), exactly one window is relaunched with
    /// `--overview` ([`survivor`]) and every other is sent `WindowClosed`: no window execs the new build only to
    /// close, and the close depends on nothing the new build understands.
    pub(in crate::router) fn relaunch_windows(&mut self, exe: &WirePath, kept_layout: bool) {
        // The plain attaches still waiting for the windows of the upgrade before this one came first.
        let mut waiting = self.take_reattach_waiting();
        let (trays, during): (Vec<_>, Vec<_>) = std::mem::take(&mut self.takeover.waiting)
            .into_iter()
            .partition(|l| matches!(l.attach, AttachTo::Tray { .. }));
        waiting.extend(during);
        for tray in trays {
            tray.hangup.shutdown();
        }
        let served = self.connections.every_id(Connection::is_window);
        let survivor = (!kept_layout)
            .then(|| {
                let ids = served
                    .iter()
                    .copied()
                    .chain(waiting.iter().map(|l| l.window));
                survivor(self.connections.last_reported_focus(), ids)
            })
            .flatten();
        let last = |w: WindowId, kept: Vec<String>| {
            let line = if kept_layout {
                kept
            } else if survivor == Some(w) {
                args(&OVERVIEW)
            } else {
                return ServerMsg::WindowClosed;
            };
            let line = WireVec::cut(line.into_iter().map(WireText::cut).collect());
            ServerMsg::Relaunch {
                exe: exe.clone(),
                args: line,
            }
        };
        for w in served {
            let Some(c) = self.remove_connection(w) else {
                continue;
            };
            let kept = c.shows().map_or_else(
                || args(&OVERVIEW),
                |s| args(&LaunchTarget::Workspace(s.workspace.get())),
            );
            let msg = last(w, kept);
            self.connections.close(w, c.link, msg);
        }
        for link in waiting {
            let w = link.window;
            let msg = last(w, waiting_args(&link.attach, link.launch.as_deref()));
            self.connections.close(w, link, msg);
        }
    }

    /// Waits at most `Intervals::relaunch_flush` for the windows' sessions to have written their last message.
    fn flush_relaunches(&mut self) {
        let sessions = self.connections.take_closing();
        let (ended_tx, ended) = bounded::<Infallible>(0);
        let joining = thread::Builder::new()
            .name("witty-relaunch".into())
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

/// The relaunch of a window with no workspace to show.
const OVERVIEW: LaunchTarget = LaunchTarget::Overview {
    confirm_quit_all: false,
};

/// Of the windows `ids`, the one that reopens when the layout was not kept: `focused`, the window that reported
/// focus most recently (where the user was, and its relaunch takes the activation token, so it comes back in front),
/// if it is among `ids`; else the lowest id, the oldest. `None` only with no window.
pub(super) fn survivor(
    focused: Option<WindowId>,
    ids: impl Iterator<Item = WindowId>,
) -> Option<WindowId> {
    let (mut lowest, mut focused_among) = (None, false);
    for id in ids {
        focused_among |= focused == Some(id);
        lowest = Some(lowest.map_or(id, |l: WindowId| l.min(id)));
    }
    if focused_among { focused } else { lowest }
}

/// The relaunch arguments of a window that waited to attach, with the layout kept: the launch it asked for, written
/// as the flags every later build's client parses (built only by `witty_platform::launch::args`), so the new server
/// meets it as that launch. A plain attach, and a handoff that only raised, relaunch with no target flag and attach
/// plain again (the reattach hold holds only plain attaches). A launch that names a program but no profile cannot be
/// written as a flag, and a workspace id the client refuses is not written: each is the Overview. `Tray` is cut
/// before this runs; it is the Overview here. A handoff that waited comes back as a window of its own: the relaunch
/// adds `--relaunched` after these flags, and that never hands off (#644, ADR-0031).
fn waiting_args(attach: &AttachTo, launch: Option<&LaunchSpec>) -> Vec<String> {
    let profile = launch
        .map(|l| l.profile.as_str())
        .filter(|p| !p.is_empty())
        .map(str::to_owned);
    if profile.is_none() && launch.is_some_and(|l| !l.command.is_empty()) {
        return args(&OVERVIEW);
    }
    let new_workspace = |cwd_from: Option<&witty_protocol::TerminalId>, name: Option<&WireName>| {
        LaunchTarget::NewWorkspace {
            cwd_from: cwd_from.map(|t| t.0).filter(|&id| id != 0),
            profile: profile.clone(),
            name: name
                .map(WireChars::as_str)
                .filter(|n| !n.trim().is_empty())
                .map(str::to_owned),
        }
    };
    let workspace = |id: &WorkspaceId| {
        if id.0 == 0 {
            OVERVIEW
        } else {
            LaunchTarget::Workspace(id.0)
        }
    };
    let target = match attach {
        AttachTo::Default | AttachTo::Profiles => return Vec::new(),
        AttachTo::Workspace(id) => workspace(id),
        AttachTo::NewWorkspace { cwd_from, name } => {
            new_workspace(cwd_from.as_ref(), name.as_ref())
        }
        AttachTo::Overview | AttachTo::Tray { .. } => OVERVIEW,
        AttachTo::Handoff { request, .. } => match request {
            HandoffRequest::Raise => return Vec::new(),
            HandoffRequest::NewWorkspace { cwd_from } => new_workspace(cwd_from.as_ref(), None),
            HandoffRequest::Workspace(id) => workspace(id),
        },
    };
    args(&target)
}

#[cfg(test)]
mod tests;
