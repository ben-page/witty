//! How the router lets go of its listener and its connections.
//!
//! Once the router decides to exit (no terminals and no window or empty
//! window left, ADR-0035; Quit All,
//! a shutdown, or a panic no terminal is blamed for), it stops listening
//! before it closes any window: no window is welcomed by a server that will
//! not serve it, and a launch can start a new server on the same socket
//! path. A closing window gets its last message, and a watchdog cuts a
//! client that stopped reading.
//!
//! At the decision, before it stops listening, it tells every window and
//! empty window once that it exits (`ServerMsg::Exiting`; never the tray
//! helper): a window closed after it opens none of the launches it queued,
//! so a launch queued just before another window's Quit All starts no
//! stray client and server (#85). Every exit that stops listening says so:
//! Quit All, a shutdown (`SIGTERM`) and a panic exit. A window whose
//! `Attach` comes after the decision (below) is not told, and neither are
//! the windows held waiting for relaunched windows (`close_reattach_waiting`,
//! in `router/reattach.rs`): they are outside `connections`, which
//! `tell_windows` walks.
//!
//! A handshake that sent `Welcome` before the stop still sends its window's
//! `Attach`, which the router no longer handles as a message: after the
//! stop it waits for those handshakes (each ends by its own deadline) and
//! closes each such window with `WindowClosed`, as it closes the others,
//! instead of leaving it to end-of-file. This covers every exit path,
//! including the natural one where the last window closed in the turn that
//! decided to exit. A handshake that had not sent `Welcome` by the stop
//! sends none: its client, already connected, sees end-of-file before
//! `Welcome` and its window shows that the server stopped, with Reconnect.
//! That is how a connection mid-handshake at the no-client deadline (below)
//! ends; the window between its connect and the stop is milliseconds
//! wide.
//!
//! A server is started for a client. One that no client reaches within its
//! wait (`ExitWaits::no_client`; its launch gave up or died) and that holds
//! no terminals exits the same way, rather than wait for ever.
//!
//! Each step after the exit decision (`Router::finish_exit`) runs even if
//! one before it panicked, so every terminal is still killed.

use std::io;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::select;
use witty_protocol::ServerMsg;

use super::messages::log_last_save;
use super::panics::contained;
use super::{Router, RouterMsg};
use crate::listener::Listening;

/// Starts a named thread running `f`: [`spawn_thread`] in production; a
/// test injects its failure.
pub(super) type SpawnThread = fn(String, Box<dyn FnOnce() + Send>) -> io::Result<()>;

/// Starts a named, detached thread running `f`.
pub(super) fn spawn_thread(name: String, f: Box<dyn FnOnce() + Send>) -> io::Result<()> {
    thread::Builder::new().name(name).spawn(f).map(drop)
}

impl Router {
    /// When the wait for a first client ends: `None` once one came, or for
    /// a wait too long to count.
    pub(super) fn no_client_wait(&self) -> Option<Instant> {
        if self.connections.had_client() {
            None
        } else {
            self.no_client_until
        }
    }

    /// The connections that keep a server without terminals alive: every
    /// window, and every empty window showing only the Overview (ADR-0035:
    /// after a reboot `witty --overview` shows Recently closed without a
    /// stray shell). Never the tray helper, which has no window to show, and
    /// no empty window once everything is ending (Quit All, a shutdown).
    pub(super) fn keeping_alive(&self) -> usize {
        let empty = if self.ending {
            0
        } else {
            self.connections.empty_windows()
        };
        self.connections.windows().count() + empty
    }

    /// The server holds nothing and nobody keeps it: it exits (once a client
    /// came, see `Connections::had_client`).
    pub(super) fn nothing_left(&self) -> bool {
        !self.git.busy() && self.model.should_exit(self.keeping_alive())
    }

    /// No client came within the wait, and the server holds nothing: it
    /// exits.
    pub(super) fn nobody_came(&self) -> bool {
        self.no_client_wait().is_some_and(|at| self.now.at >= at) && self.nothing_left()
    }

    /// The router has decided to exit: tells every window so
    /// ([`announce_exit`](Self::announce_exit)), then stops listening (see
    /// `Listening::stop`). Idempotent.
    pub(super) fn stop_listening(&mut self) {
        self.announce_exit();
        if let Some(l) = self.listening.as_mut() {
            l.stop();
        }
    }

    /// Tells every window and empty window, once, that the server exits
    /// (`ServerMsg::Exiting`), before any is closed: a window closed after it
    /// opens none of its queued launches (#85). Never the tray helper, which
    /// has no launches of its own.
    fn announce_exit(&mut self) {
        if self.exit_announced {
            return;
        }
        self.exit_announced = true;
        self.connections.tell_windows(&ServerMsg::Exiting);
    }

    /// After the exit decision: stops listening, closes every window (those
    /// welcomed before the stop too), waits for the closing sessions, the
    /// last save (bounded), kills every terminal and closes in the keeper
    /// every late orphan the inbox still holds. Each step is contained
    /// on its own (see `panics`), so a panic in one still runs the next:
    /// the terminals are killed whatever came before. `false` if a step
    /// panicked.
    pub(super) fn finish_exit(&mut self) -> bool {
        // Already done on the Quit All, shutdown and panic paths;
        // idempotent. A panic in it keeps the listener open (see
        // `Listening::stop`); the steps below read nothing of it but its
        // welcomed receiver, which `close` has let go of before the call
        // that can panic.
        let mut clean = contained("stopping listening", || self.stop_listening()).is_some();
        // A panic leaves a window welcomed before the stop unclosed (it gets
        // end-of-file) and the inbox unread: nothing reads it after this.
        clean &= contained("closing windows welcomed before the stop", || {
            self.close_welcomed();
            self.connections.close_profile_lookups();
        })
        .is_some();
        clean &= contained(
            "closing windows that waited for the relaunched windows",
            || {
                self.close_reattach_waiting();
            },
        )
        .is_some();
        clean &= self.close_connections();
        // Only the closing sessions' handles are touched; a panic leaves
        // the rest unjoined, which the server's exit ends anyway.
        clean &= contained("waiting for closing windows", || {
            for h in self.connections.take_closing() {
                // Bounded: `Connections::close` arms a watchdog that shuts a
                // stuck client's socket down, or shuts it down at once.
                let _ = h.join();
            }
        })
        .is_some();
        // The final layouts: queued unless a restart or a panic froze them (ADR-0034).
        clean &= contained("saving the final layouts", || {
            if let Some(l) = self.layouts.finish(|| self.model.saved_layout()) {
                self.persist.save_layout(l);
            }
        })
        .is_some();
        let messages = contained("saving the messages", || {
            // For a restart they were saved before the terminals ended.
            self.save_messages_last()
                .or_else(|| self.messages.for_restart.take())
        });
        clean &= messages.is_some();
        // The last Recently closed list, layouts and messages are on disk before the
        // server exits, unless the store does not finish within its wait. Only
        // the writer is touched; a panic leaves the save unawaited.
        clean &= contained("waiting for the last save", || self.persist.finish()).is_some();
        if let Some(saved) = messages.flatten() {
            log_last_save(saved.recv_timeout(Duration::ZERO));
        }
        clean &= self.terminals.kill_all();
        // Last: a late orphan the keeper link handed over while the steps above ran is in no window and held by
        // nothing here; dropping its copies would leave its program running unseen in the keeper.
        clean &= contained("closing the late orphans left in the inbox", || {
            self.close_late_orphans();
        })
        .is_some();
        clean
    }

    /// Closes in the keeper every late orphan queued in the inbox now (see `restore`), as one that comes while
    /// everything ends is; drops any other message, as the router's drop would.
    fn close_late_orphans(&mut self) {
        // Counted first, so a keeper still sending cannot keep the router here.
        for _ in 0..self.rx.len() {
            match self.rx.try_recv() {
                Ok(m) => self.close_if_late_orphan(m),
                Err(_) => break,
            }
        }
    }

    /// Closes `msg`'s terminal in the keeper if it is a late orphan; drops it otherwise.
    fn close_if_late_orphan(&mut self, msg: RouterMsg) {
        if let RouterMsg::LateOrphan(orphan) = msg {
            tracing::info!(
                terminal = orphan.id.get(),
                "an orphan came while the server exits; closed it"
            );
            self.terminals.close_orphan(orphan);
        }
    }

    /// After the stop, closes with `WindowClosed` every window whose
    /// handshake sent `Welcome` before it: waits, at most its handshake
    /// wait (each such handshake gives up by then), until each has sent its
    /// `Attach` or given up (`Listening::welcomed`), then closes each
    /// `Attach` in the inbox, and closes each late orphan in the keeper.
    /// Every other message is dropped: the router handles none after its
    /// exit decision.
    pub(super) fn close_welcomed(&mut self) {
        while let Some(m) = self.starts.deferred.pop_front() {
            self.close_attach(m);
        }
        if let Some(welcomed) = self.listening.as_ref().map(Listening::welcomed) {
            // The exit's bounded wait runs past the turn that decided it, so it reads the clock
            // itself: the turn's `now` would not advance while it waits.
            let deadline = Instant::now() + self.welcomed_wait;
            loop {
                // `default` fires only while nothing is ready: a busy inbox
                // would hold the router past the wait without this check.
                if Instant::now() >= deadline {
                    tracing::warn!("a welcomed handshake did not finish in time; going on");
                    break;
                }
                select! {
                    recv(self.rx) -> m => match m {
                        Ok(m) => self.close_attach(m),
                        // Cannot happen: the router holds senders of its inbox.
                        Err(_) => break,
                    },
                    // Disconnected (nothing is ever sent): every welcomed
                    // handshake is done, its `Attach` sent first.
                    recv(welcomed) -> _ => break,
                    // Checked at the top of the loop.
                    default(deadline.saturating_duration_since(Instant::now())) => {}
                }
            }
        }
        // What is queued now holds every `Attach` sent before the wait
        // ended; counted first, so a client still sending cannot keep the
        // router here.
        for _ in 0..self.rx.len() {
            match self.rx.try_recv() {
                Ok(m) => self.close_attach(m),
                Err(_) => break,
            }
        }
    }

    /// Closes the window of an `Attach` that arrived after the exit
    /// decision, and a late orphan in the keeper
    /// ([`close_if_late_orphan`](Self::close_if_late_orphan)); drops any
    /// other message.
    fn close_attach(&mut self, msg: RouterMsg) {
        match msg {
            RouterMsg::Attach(link) if link.attach == witty_protocol::AttachTo::Profiles => {
                self.connections.lookup_profiles(link, false);
            }
            RouterMsg::Attach(link) => {
                let w = link.window;
                tracing::info!(
                    window = w.get(),
                    "closing a window welcomed before the exit"
                );
                self.connections.close(w, link, ServerMsg::WindowClosed);
            }
            m => self.close_if_late_orphan(m),
        }
    }
}

#[cfg(test)]
mod tests;
