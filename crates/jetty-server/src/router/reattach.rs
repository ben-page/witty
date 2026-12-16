//! After an upgrade that kept the layout (see `takeover`), the older server's windows relaunch as this build and
//! attach to the workspaces they showed, by id (`--attach-workspace`). A plain attach (`AttachTo::Default`, or a
//! handoff with no window to carry it out) that comes first could take one of those workspaces: it waits.
//!
//! - **Awaiting**: the restored workspaces a window showed when the layout was saved (`SavedWorkspace::shown`), set
//!   as listening starts after a takeover whose `Ready.kept_layout` was true; never after a plain start, a crash
//!   restore, or a takeover that did not keep the layout (no window comes back to a workspace by id then).
//! - **Holding**: while any workspace awaits and `Intervals::reattach_wait` (`REATTACH_WAIT`) from listening's start
//!   has not passed, a plain attach waits, and what its window sends is held behind it (`takeover::held`, with its
//!   bounds). An attach naming a workspace, a new workspace, the Overview or the tray runs at once: none can take a
//!   returning window's workspace. A workspace awaits until a window shows it, or until it is gone.
//! - **Released**: once no workspace awaits, the waiting attaches run in arrival order, then what their windows sent.
//!   A launch's handoff looks for a window to carry it out again: one came back, or came for the launch before it.
//! - **Expired**: at the bound, each waiting attach that carries a launch opens a new workspace with it (it cannot
//!   take an awaited workspace); each other opens as an Overview window and is asked to show the Overview
//!   (`OverviewRequest::Show`). The workspaces still awaiting stay detached for a window that comes later.
//!
//! A waiting window that goes is dropped with what it sent. A server that exits while windows wait closes them; one
//! that hands itself to a newer build's relaunches them with its other windows (`takeover`), dropping what they sent.

use std::collections::BTreeSet;
use std::time::Instant;

use jetty_core::{WindowId, WorkspaceId};
use jetty_protocol::{AttachTo, ClientMsg, ServerMsg};

use super::takeover::held::Held;
use super::{Router, RouterMsg};
use crate::client::ClientLink;

/// The wait for the relaunched windows (see the module docs).
pub(super) struct Reattach {
    /// The workspaces a relaunched window is expected back to, not yet shown.
    awaiting: BTreeSet<WorkspaceId>,
    /// When the wait ends: listening's start plus `Intervals::reattach_wait`.
    until: Instant,
    /// The plain attaches waiting, in arrival order.
    held: Vec<ClientLink>,
    /// What the waiting windows sent meanwhile, in arrival order.
    commands: Held,
}

impl Reattach {
    /// The wait for windows to come back to `awaiting` until `until`; `None` when none is expected.
    pub(super) fn new(awaiting: BTreeSet<WorkspaceId>, until: Instant) -> Option<Self> {
        (!awaiting.is_empty()).then(|| Self {
            awaiting,
            until,
            held: Vec::new(),
            commands: Held::default(),
        })
    }

    /// When the wait ends.
    pub(super) fn deadline(&self) -> Instant {
        self.until
    }

    /// Whether window `w`'s attach waits.
    fn waits(&self, w: WindowId) -> bool {
        self.held.iter().any(|l| l.window == w)
    }
}

impl Router {
    /// Starts the wait for the windows relaunched to `awaiting` as listening starts after a takeover (see the module
    /// docs); nothing when `awaiting` is empty.
    pub(super) fn begin_reattach(&mut self, awaiting: BTreeSet<WorkspaceId>) {
        let Some(until) = self.now.at.checked_add(self.intervals.reattach_wait) else {
            return;
        };
        self.reattach = Reattach::new(awaiting, until);
        if let Some(r) = &self.reattach {
            tracing::info!(
                workspaces = r.awaiting.len(),
                "a plain attach waits for the relaunched windows"
            );
        }
    }

    /// `link` to attach now, or `None` when it waits for the relaunched windows: a plain attach while a workspace
    /// awaits and the bound has not passed.
    pub(super) fn hold_for_reattach(&mut self, link: ClientLink) -> Option<ClientLink> {
        let plain = match &link.attach {
            AttachTo::Handoff { request, .. } => request.attach_to() == AttachTo::Default,
            to => *to == AttachTo::Default,
        };
        if !plain {
            return Some(link);
        }
        // A bound that passed this turn serves those that waited first.
        self.settle_reattach();
        let Some(r) = self.reattach.as_mut() else {
            return Some(link);
        };
        tracing::info!(
            window = link.window.get(),
            "a plain attach waits for the relaunched windows"
        );
        r.held.push(link);
        None
    }

    /// Whether window `w`'s `msg` is held behind its waiting attach: every command but `Detach` (it leaves).
    pub(super) fn reattach_holds(&self, w: WindowId, msg: &ClientMsg) -> bool {
        !matches!(msg, ClientMsg::Detach) && self.reattach.as_ref().is_some_and(|r| r.waits(w))
    }

    /// Holds window `w`'s `msg` until its attach runs, within the held bounds.
    pub(super) fn hold_reattach_command(&mut self, w: WindowId, msg: ClientMsg) {
        if let Some(r) = self.reattach.as_mut() {
            r.commands.hold(w, msg);
        }
    }

    /// Window `w` left: if its attach waited, it is dropped with what it sent.
    pub(super) fn forget_reattach_window(&mut self, w: WindowId) {
        let Some(r) = self.reattach.as_mut() else {
            return;
        };
        r.commands.forget_window(w);
        if let Some(i) = r.held.iter().position(|l| l.window == w) {
            r.held.remove(i).hangup.shutdown();
        }
    }

    /// Each turn: a workspace a window shows, or one gone, no longer awaits. Once none does, the waiting attaches run
    /// in arrival order; at the bound, each that carries a launch opens a new workspace with it, and each other opens
    /// as an Overview window asked to show it. Then what their windows sent is handled, in arrival order.
    pub(super) fn settle_reattach(&mut self) {
        let Some(r) = self.reattach.as_mut() else {
            return;
        };
        let model = &self.model;
        r.awaiting
            .retain(|id| model.workspace(*id).is_some_and(|wk| wk.shown_in.is_none()));
        let returned = r.awaiting.is_empty();
        if !returned && self.now.at < r.until {
            return;
        }
        let Some(Reattach {
            awaiting,
            held,
            mut commands,
            ..
        }) = self.reattach.take()
        else {
            return;
        };
        if returned {
            tracing::info!(
                waiting = held.len(),
                "every relaunched window came back; the plain attaches run"
            );
        } else {
            tracing::warn!(
                waiting = held.len(),
                missing = awaiting.len(),
                "a relaunched window did not come back in time; the plain attaches with a launch open a new workspace, \
                 the others the Overview"
            );
        }
        for mut link in held {
            if returned {
                self.attach_released(link);
            } else if link.launch.is_some() {
                // What it was launched for still runs, in a workspace of its own.
                link.attach_instead(AttachTo::NewWorkspace {
                    cwd_from: None,
                    name: None,
                });
                self.attach_released(link);
            } else {
                // Asked when it attaches: now, or once a handoff under way that holds it again ends.
                link.attach_instead(AttachTo::Overview);
                link.show_overview = true;
                self.attach_released(link);
            }
        }
        for (w, msg) in commands.take().commands {
            self.handle(RouterMsg::FromClient(w, msg));
        }
    }

    /// This server hands itself to a newer build's: the plain attaches waiting, in arrival order, to be relaunched
    /// with its other windows; what they sent is dropped, as the commands a handoff held are on success.
    pub(in crate::router) fn take_reattach_waiting(&mut self) -> Vec<ClientLink> {
        let Some(r) = self.reattach.take() else {
            return Vec::new();
        };
        drop(r.commands);
        r.held
    }

    /// A server that exits while plain attaches wait closes their windows.
    pub(super) fn close_reattach_waiting(&mut self) {
        let Some(r) = self.reattach.take() else {
            return;
        };
        for link in r.held {
            let w = link.window;
            tracing::info!(
                window = w.get(),
                "closing a window that waited for the relaunched windows"
            );
            self.connections.close(w, link, ServerMsg::WindowClosed);
        }
    }
}

#[cfg(test)]
mod tests;
