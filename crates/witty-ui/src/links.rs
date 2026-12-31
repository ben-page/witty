//! The link under the pointer, as pure state: which request is pending, which file link waits on the
//! window's worker, the hover itself and whether Ctrl arms it. The pill's text and the escaping of
//! everything it shows are the child `pill_text`. The window (`app::links`) sends the requests, feeds the
//! answers in and draws.
//!
//! # Rules
//! - A request goes out only when the pointer enters a cell outside the hover's ranges, from pointer
//!   movement alone; one is pending at a time, and a newer one replaces it.
//! - An answer is dropped when its id is not the pending one, or when the pointer has left its ranges.
//! - A `File` target becomes a hover only once the worker found the file (`Some` facts); a `Url` or a
//!   refused link hovers at once.
//! - [`LinkState::drop_hover`] forgets the hover, the pending request and the pointer's cell, so nothing
//!   is asked again until the pointer moves. An update drops them too, so no underline lands on other
//!   text and an answer computed before it can't make a hover: one that scrolls or resizes the
//!   terminal, or that moves the start of a row under the hover's cells, a waiting file's cells or
//!   (with neither) the pointer's whole row, redrawn or not, or redraws such a row with other text in
//!   those cells. A repaint that leaves their text alone (`watch`, a full-screen program), or changes
//!   only its style, keeps them.

use witty_platform::DesktopApp;
use witty_preview::FileFacts;
use witty_protocol::{LinkTargetView, LinkView, Pos, TermUpdate, TerminalId};
use witty_render::{LinkLook, SelRange};

use crate::cell::Cell;

mod pill_text;

pub(crate) use pill_text::{
    Opener, PillText, has_hidden, not_for_desktop_notice, open_failure_notice, pill_text,
    push_shown,
};

/// The link under the pointer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Hover {
    /// The terminal it is in.
    pub term: TerminalId,
    /// What the server answered.
    pub link: LinkView,
    /// For a file: what the worker found. `None` for a URL or a refused link.
    pub facts: Option<FileFacts>,
    /// Ctrl is held.
    pub armed: bool,
    /// For a file: the desktop's app for its type, as the worker named it (for text, the default
    /// `text/plain` app); `None` when unknown or not a file.
    pub app: Option<DesktopApp>,
    /// For a file: whether the worker found the desktop opener may get it, when it was asked.
    pub desktop: DesktopCheck,
    /// Its visible cells when it was answered, in viewport cells.
    pub cells: Vec<SelRange>,
}

impl Hover {
    /// Whether viewport cell `cell` of a grid `cols` wide is one of its cells.
    #[must_use]
    pub fn covers(&self, cell: Cell, cols: u16) -> bool {
        self.cells.iter().any(|r| {
            r.cols_on_row(cell.row, cols)
                .is_some_and(|(a, b)| cell.col >= a && cell.col < b)
        })
    }

    /// How the renderer draws it.
    #[must_use]
    pub fn look(&self) -> LinkLook {
        if self.armed {
            LinkLook::Armed
        } else {
            LinkLook::Hover
        }
    }
}

/// Whether the desktop opener may get a hovered file, as the worker checked it with the file's facts: the
/// same checks as a Ctrl+click's (`witty_preview::desktop_refusal`, `media_desktop_refusal`). The click
/// checks again all the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DesktopCheck {
    /// No answer: not a file, a text file an editor opens, a check that could not run, or a refusal kept for a file
    /// that is slow now. The click's own check decides.
    #[default]
    NotAsked,
    /// The desktop opener may get it.
    Opens,
    /// The desktop opener could run it, or its type is unknown: it is never handed to it.
    Refused,
}

/// Whether `link` covers the position `at`.
fn covers_pos(link: &LinkView, at: Pos) -> bool {
    link.ranges.iter().any(|r| r.start <= at && at <= r.end)
}

/// Where the pointer is over a terminal: its cell and that cell's position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pointer {
    term: TerminalId,
    cell: Cell,
    at: Pos,
}

/// A `File` answer waiting for the worker's facts.
#[derive(Debug)]
struct Waiting {
    term: TerminalId,
    request: u32,
    link: LinkView,
    /// Its visible cells when it was answered, in viewport cells.
    cells: Vec<SelRange>,
}

/// What to do with a `Link` answer.
#[derive(Debug, PartialEq)]
pub(crate) enum Answer {
    /// Nothing: stale, empty, or the pointer has left it.
    Ignore,
    /// Ask the worker about this file; the hover waits for its facts.
    Facts(String),
    /// Hover this link now.
    Hover(LinkView),
}

/// The window's link state; see the module docs.
#[derive(Debug, Default)]
pub(crate) struct LinkState {
    hover: Option<Hover>,
    /// The request whose answer is wanted.
    pending: Option<(TerminalId, u32)>,
    waiting: Option<Waiting>,
    pointer: Option<Pointer>,
    /// Ctrl is held (as of this frame).
    ctrl: bool,
    /// Counts hover changes, so what is built from a hover (the pill) knows when to build again.
    generation: u64,
}

impl LinkState {
    /// The link under the pointer, if any.
    #[must_use]
    pub fn hover(&self) -> Option<&Hover> {
        self.hover.as_ref()
    }

    /// Changes whenever the hover is set or dropped.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The pointer moved over cell `cell` of `term`, at position `at`. Returns `true`
    /// when a request should go out for it (then call [`requested`](Self::requested)). Leaving the
    /// hover's ranges drops it.
    pub fn moved(&mut self, term: TerminalId, cell: Cell, at: Pos) -> bool {
        let here = Pointer { term, cell, at };
        let same = self.pointer == Some(here);
        self.pointer = Some(here);
        if let Some(h) = &self.hover {
            if h.term == term && covers_pos(&h.link, at) {
                return false;
            }
            self.forget_hover();
        }
        !same
    }

    /// A request `request` went out for the pointer's cell in `term`: it is the pending one, and any
    /// file waiting on the worker is superseded.
    pub fn requested(&mut self, term: TerminalId, request: u32) {
        self.pending = Some((term, request));
        self.waiting = None;
    }

    /// Drops the hover, the pending request, a file waiting on the worker and the pointer's cell
    /// (the pointer left the pane, the text under the hover changed or its rows moved, the view
    /// scrolled, the terminal closed, a selection drag started). Returns whether a hover was shown.
    pub fn drop_hover(&mut self) -> bool {
        self.pending = None;
        self.waiting = None;
        self.pointer = None;
        self.forget_hover()
    }

    fn forget_hover(&mut self) -> bool {
        let had = self.hover.take().is_some();
        if had {
            self.generation += 1;
        }
        had
    }

    /// Whether the pointer is in `term` over `link`.
    fn pointer_on(&self, term: TerminalId, link: &LinkView) -> bool {
        self.pointer
            .is_some_and(|p| p.term == term && covers_pos(link, p.at))
    }

    /// Takes the server's answer to request `request` in `term`. `cells_of` gives a link's visible
    /// cells as the screen is now, so a file waiting on the worker is dropped when an update changes
    /// them; a file with none is ignored.
    pub fn answer(
        &mut self,
        term: TerminalId,
        request: u32,
        link: Option<LinkView>,
        cells_of: impl FnOnce(&LinkView) -> Vec<SelRange>,
    ) -> Answer {
        if self.pending != Some((term, request)) {
            return Answer::Ignore;
        }
        self.pending = None;
        let Some(link) = link.filter(|l| self.pointer_on(term, l)) else {
            return Answer::Ignore;
        };
        match &link.target {
            LinkTargetView::File { path, .. } => {
                let cells = cells_of(&link);
                if cells.is_empty() {
                    return Answer::Ignore;
                }
                let path = path.to_string();
                self.waiting = Some(Waiting {
                    term,
                    request,
                    link,
                    cells,
                });
                Answer::Facts(path)
            }
            LinkTargetView::Url(_)
            | LinkTargetView::RefusedScheme(_)
            | LinkTargetView::RefusedHost(_) => Answer::Hover(link),
        }
    }

    /// Takes the worker's facts for the file answered to request `request` in `term`. Returns the
    /// link to hover: the file is there, its answer is still the newest and the pointer is still on
    /// it.
    pub fn facts(
        &mut self,
        term: TerminalId,
        request: u32,
        facts: Option<&FileFacts>,
    ) -> Option<LinkView> {
        let w = self.waiting.take()?;
        if (w.term, w.request) != (term, request) {
            // Not this one's facts: it still waits for its own.
            self.waiting = Some(w);
            return None;
        }
        (facts.is_some() && self.pointer_on(term, &w.link)).then_some(w.link)
    }

    /// Shows `link` in `term` as the hover, armed if Ctrl is held. `cells` are its visible cells; with
    /// none nothing is shown.
    pub fn set_hover(
        &mut self,
        term: TerminalId,
        link: LinkView,
        facts: Option<FileFacts>,
        app: Option<DesktopApp>,
        desktop: DesktopCheck,
        cells: Vec<SelRange>,
    ) {
        if cells.is_empty() {
            return;
        }
        self.hover = Some(Hover {
            term,
            link,
            facts,
            armed: self.ctrl,
            app,
            desktop,
            cells,
        });
        self.generation += 1;
    }

    /// Update `u` is about to be applied to its terminal. `unchanged` says whether it leaves given
    /// viewport cells of that terminal showing the same text at the same positions, its size and
    /// scroll included (`TermView::cells_unchanged`). It is asked about the hover's cells, a waiting
    /// file's cells, and, when there is neither, the pointer's whole row (for its pending request).
    /// When any of them does not hold, everything is dropped as by [`drop_hover`](Self::drop_hover):
    /// no underline lands on text that is no longer the link, and an answer to a request sent before
    /// the change is ignored. Returns whether a hover or a waiting file was dropped.
    pub fn update(
        &mut self,
        u: &TermUpdate,
        mut unchanged: impl FnMut(&[SelRange]) -> bool,
    ) -> bool {
        // The pointer is on at most one of them, so each is asked about its own cells alone, and the
        // pointer's row only when there is neither a hover nor a waiting file.
        debug_assert!(
            usize::from(self.hover.is_some())
                + usize::from(self.pending.is_some())
                + usize::from(self.waiting.is_some())
                <= 1,
            "a hover, a pending request and a waiting file never coexist"
        );
        let hover = self
            .hover
            .as_ref()
            .is_some_and(|h| h.term == u.term && !unchanged(&h.cells));
        let waiting = self
            .waiting
            .as_ref()
            .is_some_and(|w| w.term == u.term && !unchanged(&w.cells));
        // With a hover or a waiting file the pointer is on it, and its cells decide.
        let pointer = self.hover.is_none()
            && self.waiting.is_none()
            && self
                .pointer
                .is_some_and(|p| p.term == u.term && !unchanged(&[whole_row(p.cell.row)]));
        if hover || waiting || pointer {
            self.drop_hover();
        }
        hover || waiting
    }

    /// Ctrl is held (`true`) or not, as of this frame. Returns whether the hover's look changed.
    pub fn set_ctrl(&mut self, ctrl: bool) -> bool {
        self.ctrl = ctrl;
        match &mut self.hover {
            Some(h) if h.armed != ctrl => {
                h.armed = ctrl;
                true
            }
            _ => false,
        }
    }
}

/// The whole of viewport row `row`, whatever the grid's width ([`SelRange::cols_on_row`] stops at it).
fn whole_row(row: u16) -> SelRange {
    SelRange {
        start: (row, 0),
        end: (row, u16::MAX),
        block: false,
    }
}
