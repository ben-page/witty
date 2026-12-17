//! Where a screen update goes: the window's copy, the Overview's preview or
//! nowhere ([`Mirror::update_route`]).

use witty_protocol::TerminalId;

use super::Mirror;

impl Mirror {
    /// Where a screen update for `term` goes: the preview's screen for the
    /// `streamed` terminal outside this workspace (not `terms`: a workspace
    /// change prunes it there, and the server then sends only damage),
    /// nowhere for a stopped preview's late updates.
    pub(crate) fn update_route(
        &self,
        term: TerminalId,
        streamed: Option<TerminalId>,
    ) -> UpdateRoute {
        route(
            term,
            self.in_workspace(term),
            self.has_workspace(),
            streamed,
            &self.stopped_previews,
        )
    }
}

/// Where a screen update goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateRoute {
    /// The window's own copy (`Mirror`'s terms map).
    Window,
    /// The Overview's preview screen.
    Preview,
    /// Nowhere (still acknowledged): a preview the window stopped, whose
    /// updates were in flight.
    Drop,
}

/// Where an update for `term` goes: the window's copy when the terminal is
/// in its workspace, the preview when it is the streamed one, nowhere when
/// its stream was stopped (`stopped`, until the next workspace view) and
/// the window `has_workspace` (whose copies a stale update must not
/// replace), else the window's copy (a terminal whose workspace view has
/// not arrived yet).
///
/// A window with no workspace keeps such an update: it has no copy to
/// protect, and the update may be the first full one of a terminal joining
/// the workspace it just chose. Where an update is dropped and later needed
/// after all, the full update the server sends for the new pane's `Resize`
/// heals the screen.
pub(super) fn route(
    term: TerminalId,
    in_workspace: bool,
    has_workspace: bool,
    streamed: Option<TerminalId>,
    stopped: &[TerminalId],
) -> UpdateRoute {
    if in_workspace {
        UpdateRoute::Window
    } else if streamed == Some(term) {
        UpdateRoute::Preview
    } else if has_workspace && stopped.contains(&term) {
        UpdateRoute::Drop
    } else {
        UpdateRoute::Window
    }
}
