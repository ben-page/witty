//! A window with no workspace (`witty --overview`, the tray's Open Overview
//! with no window open): it attaches with `AttachTo::Overview` and shows
//! only the Overview, with no tab bar or panes. Closing the overlay closes
//! the window. Choosing a workspace here (`AttachHere`) sends
//! `SwitchWorkspace`; the `Workspace` view that follows makes it a
//! normal window, with the overlay closed. New Window, New Tab and New
//! Workspace attach a new workspace in place the same way. A
//! workspace the server attaches unasked (a launch's handoff, the tray's
//! open in single window mode) closes the overlay too.
//!
//! One attach at a time: each `SwitchWorkspace` sent here is followed by a
//! `Sync`, and until that `Sync`'s `Synced` (which follows every reply the
//! attach caused, its view or the notice refusing it) another choice here
//! (`AttachHere`, New Window, New Tab, New Workspace, a toast's Go to
//! Workspace) does nothing, so a double press attaches one workspace. Go to
//! Workspace starts no wait: its message goes later, with its token. A
//! reconnect ends the wait: the window's state from the old connection goes.
//! A choice whose `Sync` could not be queued (the connection ended between the
//! two sends) sets no wait.

use witty_protocol::{AttachTo, ClientMsg, LaunchSpec, OverviewRequest, WireName};

use super::ClientApp;
use crate::command::{Command, CommandKind, LaunchCommand};
use crate::profiles::launch_spec;

/// Whether this window still has no workspace.
#[derive(Default)]
pub(super) struct EmptyWindow {
    /// Attached with `AttachTo::Overview`, and no workspace view yet.
    empty: bool,
    /// The `Sync` id sent right behind an attach chosen here, until its
    /// `Synced`.
    attaching: Option<u64>,
}

/// What closing the overlay does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CloseStep {
    /// Close the overlay.
    Overlay,
    /// Close the window: the overlay is all it shows.
    Window,
    /// Keep the overlay until the chosen workspace's view arrives (a refused
    /// choice leaves the overlay open with the server's notice).
    WhenAttached,
}

/// What the Overview's command (Workspace menu, palette, shortcut) does here:
/// it toggles the overlay in this window, with no message to the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Toggle {
    /// Open the overlay.
    Open(OverviewRequest),
    /// Close it.
    Close(CloseStep),
}

impl EmptyWindow {
    /// The state of a window attaching `attach`.
    pub(super) fn new(attach: &AttachTo) -> Self {
        Self {
            empty: matches!(attach, AttachTo::Overview),
            attaching: None,
        }
    }

    /// The connection attached as `attach`. A window opened with no
    /// workspace attaches as asked, even when it had to start the server
    /// (the empty window keeps it, ADR-0035); were it to attach any other
    /// way, it would get a workspace and keep the overlay open over it.
    pub(super) fn connected(&mut self, attach: &AttachTo) {
        self.empty &= matches!(attach, AttachTo::Overview);
    }

    /// Whether the window has no workspace (it shows only the Overview).
    pub(super) fn is_empty(&self) -> bool {
        self.empty
    }

    /// Whether an attach chosen here waits for its `Synced`.
    pub(super) fn attaching(&self) -> bool {
        self.attaching.is_some()
    }

    /// The window sent an attach chosen here, then `Sync` with `sync`: no
    /// other choice attaches until that `Sync`'s `Synced`.
    pub(super) fn attach_sent(&mut self, sync: u64) {
        self.attaching = Some(sync);
    }

    /// The server sent `Synced` with `id`: it has sent every reply to the
    /// messages before that `Sync`. An attach whose `Sync` it covers had its
    /// answer (the workspace's view, or the notice refusing it), so the guard
    /// ends.
    pub(super) fn synced(&mut self, id: u64) {
        if self.attaching.is_some_and(|sync| sync <= id) {
            self.attaching = None;
        }
    }

    /// `AttachHere(to)`: the message that shows `to` in this window
    /// (`SwitchWorkspace` from a window with no workspace attaches it here).
    pub(super) fn attach(to: AttachTo) -> ClientMsg {
        ClientMsg::SwitchWorkspace { to, launch: None }
    }

    /// The message that attaches a new workspace named `name` here (`None`:
    /// a generated name), its one tab running `launch` (`SwitchWorkspace`
    /// from a window with no workspace).
    pub(super) fn attach_new(launch: LaunchSpec, name: Option<WireName>) -> ClientMsg {
        ClientMsg::SwitchWorkspace {
            to: AttachTo::NewWorkspace {
                cwd_from: None,
                name,
            },
            launch: Some(launch),
        }
    }

    /// Closing the overlay: `after_attach` when a workspace was chosen in
    /// the same step (the Overview closes after `AttachHere`).
    pub(super) fn close_step(&self, after_attach: bool) -> CloseStep {
        if !self.empty {
            CloseStep::Overlay
        } else if after_attach {
            CloseStep::WhenAttached
        } else {
            CloseStep::Window
        }
    }

    /// The Overview's command with the overlay `open` or not.
    pub(super) fn toggle(&self, open: bool) -> Toggle {
        if open {
            Toggle::Close(self.close_step(false))
        } else {
            Toggle::Open(OverviewRequest::Show)
        }
    }

    /// A workspace view arrived: the window has a workspace now. Returns
    /// whether the overlay closes: it does for the first one, whether it
    /// was chosen here or the server attached it unasked.
    pub(super) fn workspace_arrived(&mut self) -> bool {
        std::mem::take(&mut self.empty)
    }
}

/// The profile a launch command starts in a window with no workspace,
/// where it attaches a new workspace in place running that profile (never
/// a stray window or shell): New Window and New Tab the `default` profile,
/// New Tab with Profile its own. `None` for every other command (New
/// Workspace asks for a name first, then attaches the same way).
pub(super) fn attach_new_profile(cmd: &Command, default: usize) -> Option<usize> {
    match cmd.kind() {
        CommandKind::Launch(LaunchCommand::NewWindow | LaunchCommand::NewTab) => Some(default),
        CommandKind::Launch(LaunchCommand::NewTabWith(i)) => Some(i),
        CommandKind::Launch(LaunchCommand::Split(..) | LaunchCommand::SplitWith(..))
        | CommandKind::Workspace(_)
        | CommandKind::Other => None,
    }
}

impl ClientApp {
    /// Whether this window has a workspace, for the Overview's choices (a
    /// normal window counts as having one before its first view arrives).
    pub(super) fn has_workspace(&self) -> bool {
        !self.empty.is_empty()
    }

    /// A window with no workspace attaches `to` (`AttachHere`); nothing
    /// while an attach chosen here waits for its `Synced`.
    pub(super) fn attach_here(&mut self, to: AttachTo) {
        if !self.empty.attaching() {
            self.send_attach(EmptyWindow::attach(to));
        }
    }

    /// Sends `attach` (a `SwitchWorkspace`), then a `Sync` right behind it;
    /// when both were queued, the window waits for that `Sync`'s `Synced`
    /// before it attaches again. Returns whether `attach` was sent.
    pub(super) fn send_attach(&mut self, attach: ClientMsg) -> bool {
        if !self.try_send(attach) {
            return false;
        }
        let id = self.windows.next_sync();
        if self.try_send(ClientMsg::Sync { id }) {
            self.empty.attach_sent(id);
        }
        true
    }

    /// A window with no workspace attaches a new one here running the
    /// profile at `index` (as New Tab builds its launch, in the profile's
    /// own folder), named `name` (`None`: a generated name); the overlay
    /// closes when its view arrives. An index the settings no longer have
    /// does nothing, and so does a press while an attach chosen here waits
    /// for its `Synced`.
    pub(super) fn attach_new_here(&mut self, index: usize, name: Option<WireName>) {
        if self.empty.attaching() {
            return;
        }
        let Some(profile) = self.settings.get().profiles.get(index) else {
            return;
        };
        match launch_spec(
            profile,
            None,
            self.profiles.home.as_deref(),
            self.settings.get().shell_integration.enabled,
        ) {
            Ok(spec) => {
                if self.send_attach(EmptyWindow::attach_new(spec, name)) {
                    self.close_overlay(true);
                }
            }
            Err(e) => self.show_notice(format!("Not launched: {e}")),
        }
    }

    /// Closes a window with no workspace: there is nothing to detach (the
    /// server forgets it when the connection ends).
    pub(super) fn close_empty_window(&mut self) {
        self.life.mark_detached();
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// From `set_workspace`, after the Overview took the view: a window
    /// that had no workspace has one now, and its overlay closes.
    pub(super) fn empty_window_attached(&mut self) {
        if self.empty.workspace_arrived() {
            self.close_overview();
        }
    }
}

#[cfg(test)]
mod tests;
