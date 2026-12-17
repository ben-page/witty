//! The pointer's state in the window: the drags (a separator, an activity
//! panel's edge, a scrollbar thumb, the scratch terminal's bottom edge and a
//! selection), the presses reported to programs, the cell last reported for
//! motion, the click count and the wheel's remainder.
//!
//! [`PointerState`] is the one writer of all of it, but for the selection
//! drag's edge auto-scroll: the window's tick writes that drag's `auto` and
//! `at` through [`PointerState::selection_auto`]. Two drags can be on at
//! once (a press ends no drag before it starts one), so each drag has its
//! own slot. Ending drags gives back what ended ([`Ended`]): the window
//! finishes them (a separator's last ratio to the server, a panel's width or
//! the scratch height saved). A reconnect replaces the whole state.
//! `app/pointer.rs`, `app/drags.rs`, `app/scrollbar.rs` and `app/scratch.rs`
//! route the pointer's events here.
//!
//! Its child modules hold the pure rules: `clicks` (multi-click counting, the
//! cell under a point, the selection a press starts, the middle-click paste
//! target), `motion` (whether motion is reported to the program), `wheel`
//! (what a wheel movement does, and the fractional remainder) and `edge_scroll`
//! (the rows a drag held past a view's edge scrolls, and when to repaint).

use egui::Pos2;
use witty_protocol::{Pos, TabId, TerminalId};

use crate::cell::Cell;
use crate::mirror::Mirror;
use crate::panes::Separator;

pub(crate) use clicks::{ClickCounter, MULTI_CLICK_SECS, cell_at, middle_paste_target, press_kind};
pub(crate) use edge_scroll::{EdgeScroll, Room, past_edge};
pub(crate) use motion::motion_reported;
pub(crate) use wheel::{WheelAccum, WheelAction, wheel_action};

mod clicks;
mod edge_scroll;
mod motion;
mod wheel;

/// A separator being dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SepDrag {
    pub(crate) sep: Separator,
    /// The tab the split is in.
    pub(crate) tab: TabId,
    /// The last ratio dragged to (`None` until the pointer moves).
    pub(crate) ratio: Option<f32>,
}

/// A scrollbar thumb being dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ScrollDrag {
    /// The terminal whose thumb is dragged.
    pub(crate) term: TerminalId,
    /// The pointer's distance below the thumb's top when the drag began.
    pub(crate) grab_dy: f32,
    /// The offset the drag last asked the server for (the view's offset at
    /// the press until it sends one): a move sends its target only when the
    /// target differs from it.
    pub(crate) last_sent: u32,
}

/// An activity panel's edge being dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PanelDrag {
    /// The terminal whose panel is dragged.
    pub(crate) term: TerminalId,
    /// The width when the drag began.
    pub(crate) start: f32,
}

/// A mouse button held down and reported to a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReportedPress {
    pub(crate) term: TerminalId,
    /// The report button number: 0 left, 1 middle, 2 right.
    pub(crate) button: u8,
    /// The cell last reported for this press: its release goes here when
    /// the pointer's own cell is not known (the pane left the view).
    pub(crate) cell: Cell,
}

/// A terminal selection being dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SelectionDrag {
    /// The terminal the selection is in.
    pub(crate) term: TerminalId,
    /// Its auto-scroll while held past the pane's top or bottom edge.
    pub(crate) auto: EdgeScroll,
    /// The pointer's last known position in the drag: egui forgets it the
    /// pass after the pointer leaves the window, and the drag keeps going.
    pub(crate) at: Option<Pos2>,
}

/// Drags that ended, for the window to finish: a separator that moved sends
/// its last ratio, a panel edge or the scratch terminal's edge saves what it
/// changed, and a selection drag's release offers the selection as PRIMARY.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[must_use]
pub(crate) struct Ended {
    pub(crate) sep: Option<SepDrag>,
    pub(crate) panel: Option<PanelDrag>,
    /// The scratch terminal's height when its edge drag began.
    pub(crate) edge: Option<f32>,
    /// The terminal a selection drag was in.
    pub(crate) selection: Option<TerminalId>,
}

/// The drags on, one slot each: see the module doc for why not one enum.
#[derive(Clone, Copy, Debug, Default)]
struct Drags {
    sep: Option<SepDrag>,
    panel: Option<PanelDrag>,
    scroll: Option<ScrollDrag>,
    /// The scratch terminal's height when the drag of its bottom edge began.
    edge: Option<f32>,
    /// The selection drag.
    selection: Option<SelectionDrag>,
}

/// The pointer's state: see the module doc.
#[derive(Debug, Default)]
pub(crate) struct PointerState {
    drags: Drags,
    /// The reported presses held, by report button number (0 left, 1 middle,
    /// 2 right): one per button, each released once.
    reported: [Option<ReportedPress>; 3],
    /// The cell last reported for motion, whichever terminal it went to.
    last_report_cell: Option<Cell>,
    clicks: ClickCounter,
    wheel: WheelAccum,
}

impl PointerState {
    /// Whether any drag is on.
    pub(crate) fn dragging(&self) -> bool {
        let d = &self.drags;
        d.sep.is_some()
            || d.panel.is_some()
            || d.scroll.is_some()
            || d.edge.is_some()
            || d.selection.is_some()
    }

    /// Starts dragging separator `sep` of tab `tab`.
    pub(crate) fn start_sep_drag(&mut self, sep: Separator, tab: TabId) {
        self.drags.sep = Some(SepDrag {
            sep,
            tab,
            ratio: None,
        });
    }

    /// Starts dragging `term`'s activity panel edge, `start` wide.
    pub(crate) fn start_panel_drag(&mut self, term: TerminalId, start: f32) {
        self.drags.panel = Some(PanelDrag { term, start });
    }

    /// Starts dragging a scrollbar thumb.
    pub(crate) fn start_scroll_drag(&mut self, drag: ScrollDrag) {
        self.drags.scroll = Some(drag);
    }

    /// Starts dragging the scratch terminal's bottom edge, `start` high.
    pub(crate) fn start_edge_drag(&mut self, start: f32) {
        self.drags.edge = Some(start);
    }

    /// Starts a selection drag in `term`.
    pub(crate) fn start_selection_drag(&mut self, term: TerminalId) {
        self.drags.selection = Some(SelectionDrag {
            term,
            auto: EdgeScroll::default(),
            at: None,
        });
    }

    /// The separator being dragged.
    pub(crate) fn sep_drag(&self) -> Option<SepDrag> {
        self.drags.sep
    }

    /// The activity panel edge being dragged.
    pub(crate) fn panel_drag(&self) -> Option<PanelDrag> {
        self.drags.panel
    }

    /// The scrollbar thumb being dragged.
    pub(crate) fn scroll_drag(&self) -> Option<ScrollDrag> {
        self.drags.scroll
    }

    /// The scratch terminal's height when the drag of its edge began, while
    /// the drag is on.
    pub(crate) fn edge_drag(&self) -> Option<f32> {
        self.drags.edge
    }

    /// The terminal a selection drag is in.
    pub(crate) fn selection_drag(&self) -> Option<TerminalId> {
        self.drags.selection.map(|d| d.term)
    }

    /// The selection drag, for its edge auto-scroll to tick.
    pub(crate) fn selection_auto(&mut self) -> Option<&mut SelectionDrag> {
        self.drags.selection.as_mut()
    }

    /// The separator drag reached `ratio`.
    pub(crate) fn sep_dragged_to(&mut self, ratio: f32) {
        if let Some(d) = &mut self.drags.sep {
            d.ratio = Some(ratio);
        }
    }

    /// The thumb drag asked the server for `offset`.
    pub(crate) fn scroll_sent(&mut self, offset: u32) {
        if let Some(d) = &mut self.drags.scroll {
            d.last_sent = offset;
        }
    }

    /// Ends every drag (a primary release, seen or lost; a focus loss; a
    /// dialog or the Overview over the panes; a reconnect, which then
    /// replaces the whole state), returning what ended for the window to
    /// finish.
    pub(crate) fn end_drags(&mut self) -> Ended {
        let Drags {
            sep,
            panel,
            scroll: _,
            edge,
            selection,
        } = std::mem::take(&mut self.drags);
        Ended {
            sep,
            panel,
            edge,
            selection: selection.map(|d| d.term),
        }
    }

    /// Ends the thumb drag (its terminal, lane or bar is gone).
    pub(crate) fn end_scroll_drag(&mut self) {
        self.drags.scroll = None;
    }

    /// Ends the selection drag (the selection ended, or select mode took
    /// over); returns its terminal.
    pub(crate) fn end_selection_drag(&mut self) -> Option<TerminalId> {
        std::mem::take(&mut self.drags.selection).map(|d| d.term)
    }

    /// Ends each drag whose owner left the layout: a separator's tab is no
    /// longer the active tab (closed, or another shown), or a panel edge's
    /// terminal has no pane or no open panel. Returns what ended for the
    /// window to finish (a separator's last ratio goes to its own tab).
    ///
    /// A thumb drag is not checked here: following it needs its lane, so
    /// `drag_scroll` (`app/scrollbar.rs`) is the one place it ends when
    /// its terminal has no pane, no screen, no lane or no bar.
    pub(crate) fn end_orphaned_drags(&mut self, mirror: &Mirror) -> Ended {
        let mut ended = Ended::default();
        if !self.dragging() {
            return ended;
        }
        let d = &mut self.drags;
        if d.sep.is_some_and(|s| mirror.active_tab_id() != Some(s.tab)) {
            ended.sep = d.sep.take();
        }
        let has_panel = |t: TerminalId| {
            mirror.pane(t).is_some() && mirror.panels().iter().any(|(p, _)| *p == t)
        };
        if d.panel.is_some_and(|p| !has_panel(p.term)) {
            ended.panel = d.panel.take();
        }
        ended
    }

    /// The press held for report button `i`.
    pub(crate) fn reported(&self, i: usize) -> Option<ReportedPress> {
        self.reported.get(i).copied().flatten()
    }

    /// The press held for the lowest button: motion goes to its terminal.
    pub(crate) fn lowest_held(&self) -> Option<ReportedPress> {
        self.reported.iter().flatten().next().copied()
    }

    /// `press` was reported: it is held until its release, and its cell is
    /// the one last reported.
    pub(crate) fn hold(&mut self, press: ReportedPress) {
        if let Some(slot) = self.reported.get_mut(usize::from(press.button)) {
            *slot = Some(press);
        }
        self.last_report_cell = Some(press.cell);
    }

    /// Lets go of the press held for report button `i`, returning it.
    pub(crate) fn let_go(&mut self, i: usize) -> Option<ReportedPress> {
        self.reported.get_mut(i).and_then(Option::take)
    }

    /// The cell last reported for motion.
    pub(crate) fn last_report_cell(&self) -> Option<Cell> {
        self.last_report_cell
    }

    /// Motion at `cell` was reported to `term`: each press held there ends
    /// there.
    pub(crate) fn motion_reported(&mut self, term: TerminalId, cell: Cell) {
        self.last_report_cell = Some(cell);
        for r in self.reported.iter_mut().flatten() {
            if r.term == term {
                r.cell = cell;
            }
        }
    }

    /// Counts a press at `at` at `time` (seconds): 1, 2 or 3 clicks.
    pub(crate) fn click(&mut self, time: f64, at: Pos) -> u8 {
        self.clicks.press(time, at)
    }

    /// Ends the click count: the next press is a single click.
    pub(crate) fn forget_clicks(&mut self) {
        self.clicks = ClickCounter::default();
    }

    /// Adds `notches` of wheel movement (fractional) and returns the whole
    /// notches now due.
    pub(crate) fn wheel(&mut self, notches: f32) -> i32 {
        self.wheel.add(notches)
    }
}

#[cfg(test)]
impl PointerState {
    /// Whether any press is held for a program.
    pub(crate) fn holds_press(&self) -> bool {
        self.reported.iter().any(Option::is_some)
    }
}

#[cfg(test)]
mod tests;
