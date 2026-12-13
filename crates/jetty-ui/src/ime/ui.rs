//! The window's input-method composition, pure: [`ImeUi`] (what a preedit belongs to, and what
//! an event or a frame boundary does to it), what has the keyboard for it ([`ImeTarget`],
//! [`target_of`], [`allowed`]) and where the candidate window goes ([`cursor_rect`]). Its tests
//! are `ui/tests`.

use egui::Event;
use jetty_protocol::TerminalId;

use super::{ImeOut, ImeState, Preedit, PreeditCell, layout};
use crate::key_mode::InputOwner;
use crate::term_view::TermView;

/// What has the keyboard for the input method: where a preedit shows and a commit goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ImeTarget {
    /// The terminal the keyboard drives: the preedit is drawn into its grid.
    Terminal(TerminalId),
    /// The search bar open on this terminal.
    SearchBar(TerminalId),
    /// The Overview's search box, with the keys in it.
    OverviewSearch,
    /// The terminal the Overview's preview shows, with the keys in the preview.
    Preview(TerminalId),
}

impl ImeTarget {
    /// What the platform is told the text is for.
    #[must_use]
    pub(crate) const fn purpose(self) -> egui::IMEPurpose {
        match self {
            Self::Terminal(_) | Self::Preview(_) => egui::IMEPurpose::Terminal,
            Self::SearchBar(_) | Self::OverviewSearch => egui::IMEPurpose::Normal,
        }
    }
}

/// The window's composition: the IME's state, what it belongs to, and whether egui must
/// interrupt the composition in this frame's output.
#[derive(Debug, Default)]
pub(crate) struct ImeUi {
    state: ImeState,
    /// What the composition belongs to: the keyboard's target when its preedit last changed.
    target: Option<ImeTarget>,
    /// The target this frame's `PlatformOutput::ime` was written for; a field drawn later in
    /// the frame puts its caret there (`ClientApp::ime_field_drawn`).
    output_for: Option<ImeTarget>,
    /// Ask egui to interrupt the composition, once.
    interrupt: bool,
    /// The preedit laid out, reused from one layout to the next.
    cells: Vec<PreeditCell>,
}

/// What [`ImeUi::route`] makes of one event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ImeStep {
    /// Not the input method's: the event goes on to resize mode and the key router.
    Pass,
    /// Taken, with nothing to do.
    Consumed,
    /// Taken; the first preedit of a composition: it is drawn, and the keyboard's terminal
    /// returns to the live screen so the preedit shows at the cursor.
    Start,
    /// Taken; the preedit changed (or ended), so it is drawn again (or removed).
    Redraw,
    /// Taken; the composition ended with this text to type.
    Commit(String),
}

impl ImeUi {
    /// Routes one event: an `Ime` event is always taken; while a preedit shows, so are key
    /// presses, repeats and `Text`, so no key leaks into the terminal under the preedit. Key
    /// releases go on to the key router, which sends only the releases of presses it sent.
    pub(crate) fn route(&mut self, ev: &Event) -> ImeStep {
        match ev {
            Event::Ime(ime) => {
                let was_showing = self.showing();
                match self.state.on_event(ime) {
                    ImeOut::None => ImeStep::Consumed,
                    ImeOut::Preedit if was_showing => ImeStep::Redraw,
                    ImeOut::Preedit => ImeStep::Start,
                    ImeOut::Commit(text) => ImeStep::Commit(text),
                }
            }
            Event::Key { pressed: true, .. } | Event::Text(_) if self.showing() => {
                ImeStep::Consumed
            }
            _ => ImeStep::Pass,
        }
    }

    /// Whether a preedit shows.
    pub(crate) fn showing(&self) -> bool {
        self.state.preedit().is_some()
    }

    /// The preedit showing in `target`; `None` when none shows or it belongs elsewhere.
    pub(crate) fn preedit_in(&self, target: ImeTarget) -> Option<&Preedit> {
        self.state.preedit().filter(|_| self.target == Some(target))
    }

    /// Whether a preedit shows that belongs to another target than the keyboard's (`target`).
    pub(crate) fn moved(&self, target: Option<ImeTarget>) -> bool {
        self.showing() && self.target != target
    }

    /// At a frame boundary: ends a showing preedit when the keyboard's target (`target`) is not
    /// the one it belongs to, or IME is no longer allowed (focus lost, a dialog, a keyboard
    /// mode, the Overview's keys outside its search box, the setting off). See [`end`](Self::end).
    pub(crate) fn boundary(
        &mut self,
        target: Option<ImeTarget>,
        allowed: bool,
    ) -> Option<ImeTarget> {
        if self.moved(target) || (self.showing() && !allowed) {
            self.end()
        } else {
            None
        }
    }

    /// Ends a showing preedit without typing it: the composition is interrupted once, and the
    /// target the preedit must leave is returned. Nothing happens when none shows.
    pub(crate) fn end(&mut self) -> Option<ImeTarget> {
        if !self.state.clear() {
            return None;
        }
        self.interrupt = true;
        self.target.take()
    }

    /// Whether the composition must be interrupted in this frame's output; asked once a frame.
    pub(crate) fn take_interrupt(&mut self) -> bool {
        std::mem::take(&mut self.interrupt)
    }

    /// Whether an ended composition's interrupt has not gone out yet: until it has, what the
    /// IME sends still belongs to the composition that ended.
    pub(crate) fn interrupting(&self) -> bool {
        self.interrupt
    }

    /// The target the composition belongs to, when it is not `target` (the keyboard's now):
    /// the one whose overlay must leave first.
    pub(crate) fn other_than(&self, target: Option<ImeTarget>) -> Option<ImeTarget> {
        self.target.filter(|t| Some(*t) != target)
    }

    /// Makes the composition belong to `target` (the keyboard's now) while a preedit shows,
    /// to nothing otherwise. The overlay of the target it leaves is removed first
    /// ([`other_than`](Self::other_than)).
    pub(crate) fn belong_to(&mut self, target: Option<ImeTarget>) {
        self.target = if self.showing() { target } else { None };
    }

    /// Starts a frame's output: no target has its IME output written yet.
    pub(crate) fn clear_output_for(&mut self) {
        self.output_for = None;
    }

    /// Records the target this frame's `PlatformOutput::ime` is written for.
    pub(crate) fn set_output_for(&mut self, target: ImeTarget) {
        self.output_for = Some(target);
    }

    /// Whether this frame's `PlatformOutput::ime` was written for `target`.
    pub(crate) fn output_is_for(&self, target: ImeTarget) -> bool {
        self.output_for == Some(target)
    }

    /// Draws the preedit into `v`, laid out at its real cursor
    /// ([`TermView::program_cursor`]; `grid.cursor` is the caret while a preedit is drawn), or
    /// removes the overlay when none shows.
    pub(crate) fn draw(&mut self, v: &mut TermView) {
        if let Some(p) = self.state.preedit() {
            let caret = layout(p, v.program_cursor.col, v.grid.cols(), &mut self.cells);
            v.set_preedit(Some((&self.cells, caret)));
        } else {
            v.set_preedit(None);
        }
    }
}

/// What the input method serves for `owner` ([`InputOwner`]): the terminal that owns the keys,
/// the open search bar (`bar`, the terminal it searches: of the keyboard modes it alone takes
/// text), the Overview's search box while the keys are in it (`box_has_keys`), or the Overview's
/// typing target (`typing`: the previewed terminal while the preview has the keys). Nothing for a
/// dialog (its text fields are egui's, which set the input method themselves), menu mode,
/// another keyboard mode, the rest of the Overview or an empty window.
#[must_use]
pub(crate) fn target_of(
    owner: InputOwner,
    bar: Option<TerminalId>,
    box_has_keys: bool,
    typing: Option<TerminalId>,
) -> Option<ImeTarget> {
    match owner {
        InputOwner::Dialog | InputOwner::Menu(_) | InputOwner::Nobody => None,
        InputOwner::Overview if box_has_keys => Some(ImeTarget::OverviewSearch),
        InputOwner::Overview => typing.map(ImeTarget::Preview),
        InputOwner::Mode => bar.map(ImeTarget::SearchBar),
        InputOwner::Ime(t) | InputOwner::Terminal(t) => Some(ImeTarget::Terminal(t)),
    }
}

/// Whether IME may run: the setting (`[keyboard] ime`) on, the terminal area
/// focused (the window focused and its focus widget holding egui's focus;
/// the search bar and the Overview's search box are painted, not `TextEdit`s,
/// so the terminal area keeps egui's focus while they take the keys), and
/// something for it to serve ([`target_of`]).
#[must_use]
pub(crate) fn allowed(setting: bool, focused: bool, target: Option<ImeTarget>) -> bool {
    setting && focused && target.is_some()
}

/// The cursor cell's rect in points, from the grid rect (points), the cell size in pixels and
/// pixels per point.
#[must_use]
pub(crate) fn cursor_rect(
    grid: egui::Rect,
    cell_px: (f32, f32),
    ppp: f32,
    col: u16,
    row: u16,
) -> egui::Rect {
    let size = egui::vec2(cell_px.0 / ppp, cell_px.1 / ppp);
    let at = egui::vec2(f32::from(col) * size.x, f32::from(row) * size.y);
    egui::Rect::from_min_size(grid.min + at, size)
}

#[cfg(test)]
mod tests;
