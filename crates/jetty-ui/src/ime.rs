//! Input methods (IME), pure: egui's [`ImeEvent`]s become a preedit to show or text to type
//! ([`ImeState`]), and a preedit becomes cells on the cursor row ([`layout`]). The window
//! draws the cells into the terminal grid with [`TermView::set_preedit`](crate::term_view::TermView::set_preedit)
//! so the terminal renderer's fonts draw them. The window's composition ([`ImeUi`]: what a preedit
//! belongs to, and what an event or a frame boundary does to it) is pure too; the `ClientApp`
//! methods in `app/ime.rs` apply it. Its tests are in `tests` (the state and layout) and `ui_tests`.

use egui::{Event, ImeEvent};
use jetty_protocol::TerminalId;
use unicode_width::UnicodeWidthChar;

use crate::key_mode::InputOwner;
use crate::term_view::TermView;

/// The composition in progress.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preedit {
    /// The text being composed.
    pub text: String,
    /// The IME's active range (or caret, when empty), in chars of `text`.
    pub active: Option<std::ops::Range<usize>>,
}

/// What one IME event means for the terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImeOut {
    /// Nothing changed.
    None,
    /// The preedit changed (shown, replaced or ended): read [`ImeState::preedit`].
    Preedit,
    /// Text to type into the terminal; the composition has ended.
    Commit(String),
}

/// The input method's state for one window.
#[derive(Debug, Default)]
pub struct ImeState {
    /// The preedit showing, if any.
    preedit: Option<Preedit>,
}

impl ImeState {
    /// Applies one IME event.
    ///
    /// A `Preedit` with text (other than `"\n"` or `"\r"`) shows it; an empty one ends the
    /// composition (fcitx5 on Wayland repeats it, so it is idempotent). A `Commit` ends the
    /// composition and returns its text without C0/C1 controls; an empty, `"\n"` or `"\r"` commit
    /// types nothing (the Enter key event delivers Enter) and reports [`ImeOut::Preedit`] only if a
    /// preedit was showing. `DeleteSurrounding` (a terminal cannot delete text it did not type)
    /// and the deprecated `Enabled`/`Disabled` change nothing.
    pub fn on_event(&mut self, ev: &ImeEvent) -> ImeOut {
        match ev {
            ImeEvent::Preedit {
                text,
                active_range_chars,
            } => {
                if is_newline(text) {
                    ImeOut::None
                } else if text.is_empty() {
                    self.end()
                } else {
                    self.show(text, active_range_chars.clone())
                }
            }
            ImeEvent::Commit(text) => {
                // `char::is_control` is C0, DEL and C1, so a lone "\n" or "\r" types nothing.
                let typed: String = text.chars().filter(|c| !c.is_control()).collect();
                let ended = self.end();
                if typed.is_empty() {
                    ended
                } else {
                    ImeOut::Commit(typed)
                }
            }
            // A terminal cannot delete text it did not type; egui-winit still sends the
            // deprecated `Disabled` on Windows.
            #[allow(deprecated)]
            ImeEvent::DeleteSurrounding { .. } | ImeEvent::Enabled | ImeEvent::Disabled => {
                ImeOut::None
            }
        }
    }

    /// Shows `text`, reusing the preedit's buffer; [`ImeOut::None`] if it already shows.
    fn show(&mut self, text: &str, active: Option<std::ops::Range<usize>>) -> ImeOut {
        let p = self.preedit.get_or_insert_with(Preedit::default);
        if p.text == text && p.active == active {
            return ImeOut::None;
        }
        p.text.clear();
        p.text.push_str(text);
        p.active = active;
        ImeOut::Preedit
    }

    /// Ends the composition: [`ImeOut::Preedit`] if one was showing.
    fn end(&mut self) -> ImeOut {
        if self.clear() {
            ImeOut::Preedit
        } else {
            ImeOut::None
        }
    }

    /// The preedit showing; `None` when no composition shows.
    pub fn preedit(&self) -> Option<&Preedit> {
        self.preedit.as_ref()
    }

    /// Ends the composition without typing anything. True if a preedit was showing.
    pub fn clear(&mut self) -> bool {
        self.preedit.take().is_some()
    }
}

/// A lone `"\n"` or `"\r"`: the Enter key event delivers Enter (egui's `TextEdit` ignores the
/// same, `egui-0.38.0/src/widgets/text_edit/builder.rs:1467-1472`).
fn is_newline(text: &str) -> bool {
    text == "\n" || text == "\r"
}

/// One preedit cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreeditCell {
    /// The cell's column on the row.
    pub col: u16,
    /// The base char plus any zero-width chars after it.
    pub text: String,
    /// True when the char spans this column and the next.
    pub wide: bool,
    /// True when the char is in the IME's (non-empty) active range: drawn inverse.
    pub active: bool,
}

/// Lays `p` out on a row of `cols` cells starting at `cursor_col`: never wraps; shifted left
/// to end at the last column; the tail when longer than the row. Widths come from
/// `unicode-width`, the server engine's width table (jetty-vt's rule), so a wide char takes
/// two cells and is never split. Reuses the text buffers already in `out`. Returns the cells and
/// the caret column: the end of the active range, else the end of the text. That is `cols` when
/// the caret follows a preedit ending at the last column;
/// [`TermView::set_preedit`](crate::term_view::TermView::set_preedit) keeps the cursor on the
/// row, and the caret's offset from the first cell stays exact.
pub fn layout(p: &Preedit, cursor_col: u16, cols: u16, out: &mut Vec<PreeditCell>) -> u16 {
    let active = p.active.clone().filter(|r| r.start < r.end);
    // The char index the caret sits before.
    let caret_char = p.active.as_ref().map_or(usize::MAX, |r| r.end);
    // Pass 1: one cell per char of non-zero width, columns from 0; zero-width chars join the
    // cell before them, and controls are dropped.
    let mut n = 0usize;
    let mut width = 0u16;
    let mut caret = None;
    for (i, ch) in p.text.chars().enumerate() {
        if i == caret_char {
            caret = Some(width);
        }
        let w = match ch.width() {
            Some(0) => {
                if let Some(cell) = n.checked_sub(1).and_then(|last| out.get_mut(last)) {
                    cell.text.push(ch);
                    cell.active |= active.as_ref().is_some_and(|r| r.contains(&i));
                }
                continue;
            }
            Some(1) => 1u16,
            Some(_) => 2,
            None => continue,
        };
        if n == out.len() {
            out.push(PreeditCell {
                col: 0,
                text: String::new(),
                wide: false,
                active: false,
            });
        }
        let cell = &mut out[n];
        cell.col = width;
        cell.text.clear();
        cell.text.push(ch);
        cell.wide = w == 2;
        cell.active = active.as_ref().is_some_and(|r| r.contains(&i));
        n += 1;
        width = width.saturating_add(w);
    }
    out.truncate(n);
    let caret = caret.unwrap_or(width);
    // Pass 2: drop whole cells from the head until the rest fits the row (a wide char is
    // never split), then shift left so it ends by the last column.
    let head = out
        .iter()
        .position(|c| width - c.col <= cols)
        .unwrap_or(out.len());
    let skipped = out.get(head).map_or(width, |c| c.col);
    out.drain(..head);
    let span = width - skipped;
    let start = cursor_col.min(cols - span);
    for c in out.iter_mut() {
        c.col = c.col - skipped + start;
    }
    start + caret.saturating_sub(skipped).min(span)
}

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
#[cfg(test)]
mod ui_tests;
