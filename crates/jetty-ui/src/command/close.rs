//! What closing tabs or a pane ends on the server, and the question a close
//! asks first when a program is running ([`close_question`]). Pure.

use jetty_protocol::{TabId, TerminalId, WorkspaceView};

use super::tab_terms;

/// What a close ends on the server: the closed tabs' (or the pane's)
/// terminals, and the scratch terminal when the close leaves the workspace
/// with no tab (the server then ends the workspace and its scratch terminal; the window does what the workspace's end
/// decides).
#[derive(Debug, PartialEq)]
pub(crate) struct Ended {
    /// The closed tabs' terminals, or the closed pane.
    pub terms: Vec<TerminalId>,
    /// The scratch terminal, if the close ends it too.
    pub scratch: Option<TerminalId>,
}

/// What closing the tabs whose id passes `which` ends.
pub(crate) fn tabs_close_ends(ws: &WorkspaceView, which: &dyn Fn(TabId) -> bool) -> Ended {
    let mut terms = Vec::new();
    let mut closed = 0;
    for tab in ws.tabs.iter().filter(|tab| which(tab.id)) {
        terms.extend(tab_terms(tab));
        closed += 1;
    }
    Ended {
        terms,
        scratch: scratch_if(ws, closed > 0 && closed == ws.tabs.len()),
    }
}

/// What closing the pane (or scratch terminal) `term` ends.
pub(crate) fn pane_close_ends(ws: &WorkspaceView, term: TerminalId) -> Ended {
    let last_pane = match ws.tabs.as_slice() {
        [only] => tab_terms(only).eq([term]),
        _ => false,
    };
    Ended {
        terms: vec![term],
        scratch: scratch_if(ws, last_pane),
    }
}

/// The workspace's scratch terminal when `empties` (the close leaves no tab).
fn scratch_if(ws: &WorkspaceView, empties: bool) -> Option<TerminalId> {
    ws.scratch.as_ref().filter(|_| empties).map(|s| s.term)
}

/// Asked when a close would end a busy scratch terminal.
pub(crate) const SCRATCH_BUSY: &str =
    "A program is still running in the Scratch Terminal. Close the window's last tab and end it?";
/// Asked when both the closed terminals and the scratch terminal are busy.
pub(crate) const BOTH_BUSY: &str = "Programs are still running in this tab and in the Scratch Terminal. \
     Close the window's last tab and end them?";

/// The question a close asks before it runs, or `None` to close at once.
/// `own` asks about a busy terminal among `ended.terms`.
pub(crate) fn close_question<'q>(
    ended: &Ended,
    busy: impl Fn(TerminalId) -> bool,
    own: &'q str,
) -> Option<&'q str> {
    let own_busy = ended.terms.iter().any(|&t| busy(t));
    match (own_busy, ended.scratch.is_some_and(&busy)) {
        (_, false) => own_busy.then_some(own),
        (false, true) => Some(SCRATCH_BUSY),
        (true, true) => Some(BOTH_BUSY),
    }
}
