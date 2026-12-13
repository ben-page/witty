//! Input-method composition in the window. `Event::Ime` goes to what has the keyboard
//! ([`ImeTarget`]): the keyboard's terminal (`key_target`, the scratch terminal when it has the
//! keyboard), the open search bar, the Overview's search box, or the terminal the Overview's
//! preview shows while the preview has the keys. In a terminal the preedit is drawn into its grid
//! (the overlay of [`TermView::set_preedit`]) and a commit goes there as `ClientMsg::Text` (typed
//! input; the server encodes it); for the preview, into the screen the preview paints (the
//! window's own view of the terminal, else the streamed one), whose copy shows it through the
//! crop, and a commit goes to the previewed terminal as the preview's typed text does. In a field
//! the field draws the preedit after its text and a commit is typed into it. While a preedit
//! shows no key press, repeat or text reaches the target. Once a frame the window tells egui where the caret is ([`IMEOutput`],
//! purpose `Terminal` or `Normal`) while IME is allowed, and nothing otherwise, which turns the
//! platform's IME off. The decisions are pure ([`ImeUi`], [`target_of`], [`allowed`],
//! [`cursor_rect`]); the `ClientApp` methods apply them.

use egui::Event;
use egui::output::IMEOutput;
use jetty_protocol::TerminalId;

use super::ClientApp;
use crate::ime::{ImeOut, ImeState, Preedit, PreeditCell, layout};
use crate::key_mode::InputOwner;
use crate::key_units::KeyUnit;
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
    pub(super) const fn purpose(self) -> egui::IMEPurpose {
        match self {
            Self::Terminal(_) | Self::Preview(_) => egui::IMEPurpose::Terminal,
            Self::SearchBar(_) | Self::OverviewSearch => egui::IMEPurpose::Normal,
        }
    }
}

/// The window's composition: the IME's state, what it belongs to, and whether egui must
/// interrupt the composition in this frame's output.
#[derive(Debug, Default)]
pub(super) struct ImeUi {
    state: ImeState,
    /// What the composition belongs to: the keyboard's target when its preedit last changed.
    target: Option<ImeTarget>,
    /// The target this frame's `PlatformOutput::ime` was written for; a field drawn later in
    /// the frame puts its caret there ([`ClientApp::ime_field_drawn`]).
    output_for: Option<ImeTarget>,
    /// Ask egui to interrupt the composition, once.
    interrupt: bool,
    /// The preedit laid out, reused from one layout to the next.
    cells: Vec<PreeditCell>,
}

/// What [`ImeUi::route`] makes of one event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ImeStep {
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
    pub(super) fn route(&mut self, ev: &Event) -> ImeStep {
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
    pub(super) fn showing(&self) -> bool {
        self.state.preedit().is_some()
    }

    /// The preedit showing in `target`; `None` when none shows or it belongs elsewhere.
    pub(crate) fn preedit_in(&self, target: ImeTarget) -> Option<&Preedit> {
        self.state.preedit().filter(|_| self.target == Some(target))
    }

    /// Whether a preedit shows that belongs to another target than the keyboard's (`target`).
    pub(super) fn moved(&self, target: Option<ImeTarget>) -> bool {
        self.showing() && self.target != target
    }

    /// At a frame boundary: ends a showing preedit when the keyboard's target (`target`) is not
    /// the one it belongs to, or IME is no longer allowed (focus lost, a dialog, a keyboard
    /// mode, the Overview's keys outside its search box, the setting off). See [`end`](Self::end).
    pub(super) fn boundary(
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
    pub(super) fn end(&mut self) -> Option<ImeTarget> {
        if !self.state.clear() {
            return None;
        }
        self.interrupt = true;
        self.target.take()
    }

    /// Whether the composition must be interrupted in this frame's output; asked once a frame.
    pub(super) fn take_interrupt(&mut self) -> bool {
        std::mem::take(&mut self.interrupt)
    }

    /// Whether an ended composition's interrupt has not gone out yet: until it has, what the
    /// IME sends still belongs to the composition that ended.
    pub(super) fn interrupting(&self) -> bool {
        self.interrupt
    }

    /// Draws the preedit into `v`, laid out at its real cursor
    /// ([`TermView::program_cursor`]; `grid.cursor` is the caret while a preedit is drawn), or
    /// removes the overlay when none shows.
    fn draw(&mut self, v: &mut TermView) {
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
pub(super) fn target_of(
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
pub(super) fn allowed(setting: bool, focused: bool, target: Option<ImeTarget>) -> bool {
    setting && focused && target.is_some()
}

/// The cursor cell's rect in points, from the grid rect (points), the cell size in pixels and
/// pixels per point.
#[must_use]
pub(super) fn cursor_rect(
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

impl ClientApp {
    /// Handles a unit of `Event::Ime` (always consumed), and while a preedit shows, consumes
    /// key presses and repeats (with their text) and `Text` (releases pass). The preedit is
    /// drawn into the keyboard's terminal, the screen the preview paints, or by the field that
    /// has the keys; a commit goes to the terminal as `ClientMsg::Text` through `send_text`
    /// (typed input: it returns the terminal to the live screen and clears the selection), to
    /// the previewed terminal as the preview's typed text, or is typed into the field. While
    /// IME is not allowed, what the platform still sends is neither shown nor typed. Nor is what
    /// it sends for a preedit shown in a target that has since lost the keyboard (the
    /// composition ends there at the next unit), up to the frame's output, which carries the interrupt: winit
    /// delivers the end of a composition as a batch (an empty preedit, then the commit).
    pub(super) fn ime_event(&mut self, unit: &KeyUnit<'_>) -> bool {
        let ev = unit.event;
        // A preedit whose target lost the keys since the frame's boundary
        // (a click the Overview applied after it) ends before any unit, so
        // keys reach what has them now.
        if self.ime.moved(self.ime_target())
            && let Some(t) = self.ime.end()
        {
            self.ime_remove(t);
        }
        if matches!(ev, Event::Ime(_)) && (!self.ime_allowed() || self.ime.interrupting()) {
            return true;
        }
        match self.ime.route(ev) {
            ImeStep::Pass => false,
            ImeStep::Consumed => true,
            ImeStep::Start => {
                if let Some(ImeTarget::Terminal(t)) = self.ime_target() {
                    self.scroll_to_live(t);
                }
                self.ime_redraw();
                true
            }
            ImeStep::Redraw => {
                self.ime_redraw();
                true
            }
            ImeStep::Commit(text) => {
                self.ime_redraw();
                self.ime_commit(text);
                true
            }
        }
    }

    /// What the input method serves now ([`target_of`], by [`Self::input_owner`]).
    pub(crate) fn ime_target(&self) -> Option<ImeTarget> {
        target_of(
            self.input_owner(),
            self.mode.search().map(|b| b.term),
            self.overview
                .as_ref()
                .is_some_and(crate::overview::overlay::OverviewState::searching),
            self.overview
                .as_ref()
                .and_then(crate::overview::overlay::OverviewState::typing_target),
        )
    }

    /// Whether IME may run now ([`allowed`], for [`Self::ime_target`]).
    pub(super) fn ime_allowed(&self) -> bool {
        let focus = super::view::terminal_focus_id();
        let focused = self.ctx.input(|i| i.focused) && self.ctx.memory(|m| m.has_focus(focus));
        allowed(self.settings.get().keyboard.ime, focused, self.ime_target())
    }

    /// Types a commit into what has the keys: the terminal as text, the previewed terminal as
    /// the preview's text (never `send_text`, which aims at the window's keyboard terminal), a
    /// field into its query.
    fn ime_commit(&mut self, text: String) {
        match self.ime_target() {
            Some(ImeTarget::Terminal(_)) => self.send_text(text),
            Some(ImeTarget::SearchBar(_)) => self.search_commit(&text),
            Some(ImeTarget::OverviewSearch) => {
                if let Some(ov) = &mut self.overview {
                    ov.type_commit(&text);
                }
            }
            Some(ImeTarget::Preview(_)) => {
                if let Some(ov) = &mut self.overview {
                    ov.type_text_into_preview(text);
                }
            }
            None => {}
        }
    }

    /// Once a frame, after the pointer (the keyboard's target and the cursor are this
    /// frame's): ends a preedit IME may no longer show or whose target lost the keyboard,
    /// draws the preedit again into a terminal's view (or the preview's screen) that dropped it
    /// (a new size) or had none, and sets `PlatformOutput::ime` while IME is allowed. Otherwise
    /// `ime` stays as it is (`None`, or a dialog's text field's), and egui-winit turns the
    /// platform's IME off. For a terminal the rect is its grid and the caret its cursor cell;
    /// for the preview, the preview's grid rect (`preview`, the Overview's this frame) and the
    /// caret in the copy it paints (the cursor less the crop's first row and column, so the
    /// column follow keeps it inside). `area` (the panes area) stands in until it has a rect and
    /// a screen, and for a field until the field is drawn later in the frame
    /// ([`Self::ime_field_drawn`]). Allocates nothing.
    pub(super) fn ime_output(
        &mut self,
        ui: &egui::Ui,
        area: egui::Rect,
        preview: Option<egui::Rect>,
    ) {
        let allowed = self.ime_allowed();
        let target = self.ime_target();
        if let Some(t) = self.ime.boundary(target, allowed) {
            self.ime_remove(t);
        }
        // Taken every frame, so an interrupt asked for while IME was off is not sent later.
        let interrupt = self.ime.take_interrupt();
        self.ime.output_for = None;
        let Some(target) = target.filter(|_| allowed) else {
            return;
        };
        if self.ime.showing() && self.ime_screen(target).is_some_and(|v| !v.has_preedit()) {
            self.ime_redraw();
        }
        let placed = match target {
            ImeTarget::Terminal(t) => self.terminal_caret(t),
            ImeTarget::Preview(_) => preview.and_then(|grid| self.preview_caret(grid)),
            ImeTarget::SearchBar(_) | ImeTarget::OverviewSearch => None,
        };
        let (rect, cursor) =
            placed.unwrap_or((area, egui::Rect::from_min_size(area.min, egui::Vec2::ZERO)));
        self.ime.output_for = Some(target);
        ui.output_mut(|o| {
            o.ime = Some(IMEOutput {
                purpose: target.purpose(),
                rect,
                cursor_rect: cursor,
                should_interrupt_composition: interrupt,
            });
        });
    }

    /// The screen a preedit for `target` is drawn into: the terminal's view, or the screen the
    /// preview paints ([`OverviewState::screen`](crate::overview::overlay::OverviewState::screen));
    /// none for a field.
    fn ime_screen(&self, target: ImeTarget) -> Option<&TermView> {
        match target {
            ImeTarget::Terminal(t) => self.mirror.term(t),
            ImeTarget::Preview(t) => {
                let own = Self::own_screen(&self.mirror, t);
                self.overview.as_ref()?.screen(own)
            }
            ImeTarget::SearchBar(_) | ImeTarget::OverviewSearch => None,
        }
    }

    /// A terminal's grid rect and its drawn cursor cell (the caret while composing), kept on
    /// the grid; `None` until it has a rect and a screen.
    fn terminal_caret(&self, t: TerminalId) -> Option<(egui::Rect, egui::Rect)> {
        let grid = self.inner_of(t)?;
        let g = &self.mirror.term(t)?.grid;
        let col = g.cursor.col.min(g.cols().saturating_sub(1));
        let row = g.cursor.row.min(g.rows().saturating_sub(1));
        Some((grid, cursor_rect(grid, self.cell_px, self.ppp, col, row)))
    }

    /// The preview's grid rect `grid` and the caret's cell in the copy it paints (synced here
    /// as the frame prepares it, so the crop and the column follow are this frame's), kept on
    /// the copy; `None` with no screen to paint.
    fn preview_caret(&mut self, grid: egui::Rect) -> Option<(egui::Rect, egui::Rect)> {
        let shown = self.preview_grid(grid)?;
        let col = shown.cursor.col.min(shown.cols().saturating_sub(1));
        let row = shown.cursor.row.min(shown.rows().saturating_sub(1));
        Some((grid, cursor_rect(grid, self.cell_px, self.ppp, col, row)))
    }

    /// A field drawn this frame (`target`, at `rect`, its caret at `caret`) gives the platform
    /// its place, when this frame's IME output was written for it.
    pub(super) fn ime_field_drawn(
        &self,
        ctx: &egui::Context,
        target: ImeTarget,
        rect: egui::Rect,
        caret: egui::Rect,
    ) {
        if self.ime.output_for != Some(target) {
            return;
        }
        ctx.output_mut(|o| {
            if let Some(ime) = &mut o.ime {
                ime.rect = rect;
                ime.cursor_rect = caret;
            }
        });
    }

    /// A pointer press landed on a pane: a showing preedit ends (the click moves the keyboard,
    /// reports to the program or starts a selection).
    pub(super) fn ime_pointer_press(&mut self) {
        if let Some(t) = self.ime.end() {
            self.ime_remove(t);
        }
    }

    /// Gives the preedit to what has the keys: drawn into the keyboard's terminal or the screen
    /// the preview paints (or removed when none shows); a field draws it from
    /// [`ImeUi::preedit_in`]. An overlay still in another terminal leaves it first, and one in a
    /// screen the preview no longer paints (streamed to own or back) leaves that.
    fn ime_redraw(&mut self) {
        let target = self.ime_target();
        if let Some(old) = self.ime.target.filter(|t| Some(*t) != target) {
            self.ime_remove(old);
        }
        self.ime.target = if self.ime.showing() { target } else { None };
        match target {
            Some(ImeTarget::Terminal(t)) => {
                if let Some(v) = self.mirror.term_mut(t) {
                    self.ime.draw(v);
                }
            }
            Some(ImeTarget::Preview(t)) => {
                self.ime_remove(ImeTarget::Preview(t));
                if let Some(v) =
                    Self::previewed_screen_mut(&mut self.mirror, self.overview.as_mut(), t)
                {
                    self.ime.draw(v);
                }
                if let Some(ov) = &mut self.overview {
                    ov.screen_changed(t);
                }
            }
            Some(ImeTarget::SearchBar(_) | ImeTarget::OverviewSearch) | None => {}
        }
    }

    /// The screen the Overview's preview paints changed (its terminal joined or left the
    /// window's workspace): a preedit still the preview's leaves the old screen and is drawn
    /// into the new. One whose target changed is left to the frame's boundary, which ends it.
    pub(super) fn ime_preview_screen_changed(&mut self) {
        if matches!(self.ime.target, Some(ImeTarget::Preview(_)))
            && self.ime.target == self.ime_target()
        {
            self.ime_redraw();
        }
    }

    /// Removes the preedit overlay from a terminal's view, or from every screen of the
    /// previewed terminal (the window's copy and the streamed one: the preview may paint
    /// another than the one it was drawn into); a field drew it from the composition, so it has
    /// nothing to remove.
    fn ime_remove(&mut self, target: ImeTarget) {
        match target {
            ImeTarget::Terminal(term) => {
                if let Some(v) = self.mirror.term_mut(term) {
                    v.set_preedit(None);
                }
            }
            ImeTarget::Preview(term) => {
                if let Some(v) = self.mirror.term_mut(term) {
                    v.set_preedit(None);
                }
                if let Some(ov) = &mut self.overview {
                    if let Some(v) = ov.streamed_screen_mut(term) {
                        v.set_preedit(None);
                    }
                    ov.screen_changed(term);
                }
            }
            ImeTarget::SearchBar(_) | ImeTarget::OverviewSearch => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers, pos2, vec2};
    use jetty_protocol::TermUpdate;

    use crate::key_mode::Over;
    use crate::test_events::{commit, key_event, preedit, text};

    /// A blank view of `cols` × `rows` with the cursor at (`col`, `row`).
    fn view(cols: u16, rows: u16, col: u16, row: u16) -> TermView {
        let mut u = TermUpdate::default();
        u.cols = cols;
        u.rows = rows;
        u.full = true;
        u.cursor.col = col;
        u.cursor.row = row;
        let mut v = TermView::default();
        v.apply(&u);
        v
    }

    fn row_text(v: &TermView, r: u16) -> String {
        let s: String = v
            .grid
            .row(r)
            .iter()
            .map(|c| {
                if c.text.is_empty() {
                    " "
                } else {
                    c.text.as_str()
                }
            })
            .collect();
        s.trim_end().to_owned()
    }

    /// An `ImeUi` with `t` shown as a preedit, belonging to terminal `term` and drawn into `v`.
    fn composing(t: &str, term: TerminalId, v: &mut TermView) -> ImeUi {
        let mut ime = ImeUi::default();
        assert_eq!(ime.route(&preedit(t)), ImeStep::Start);
        ime.target = on(term);
        ime.draw(v);
        ime
    }

    /// The keyboard's terminal, which owns the keys.
    fn t1() -> TerminalId {
        TerminalId::from(1)
    }

    /// Terminal `t` as the input method's target.
    #[allow(clippy::unnecessary_wraps)]
    fn on(t: TerminalId) -> Option<ImeTarget> {
        Some(ImeTarget::Terminal(t))
    }

    #[test]
    fn only_the_first_preedit_of_a_composition_starts_it() {
        let mut ime = ImeUi::default();
        assert_eq!(ime.route(&preedit("n")), ImeStep::Start);
        assert_eq!(ime.route(&preedit("ni")), ImeStep::Redraw);
        assert_eq!(ime.route(&commit("你")), ImeStep::Commit("你".to_owned()));
        // A new composition starts again.
        assert_eq!(ime.route(&preedit("h")), ImeStep::Start);
        // An empty preedit ends it: drawn again, which removes it.
        assert_eq!(ime.route(&preedit("")), ImeStep::Redraw);
        assert!(!ime.showing());
    }

    #[test]
    fn ime_rect_is_the_cursor_cell_in_points() {
        let grid = egui::Rect::from_min_size(pos2(10.0, 40.0), vec2(300.0, 200.0));
        let r = cursor_rect(grid, (9.0, 18.0), 1.5, 4, 2);
        assert_eq!(r.min, pos2(34.0, 64.0));
        assert_eq!(r.size(), vec2(6.0, 12.0));
        // The first cell is the grid's corner.
        assert_eq!(cursor_rect(grid, (9.0, 18.0), 1.5, 0, 0).min, grid.min);
    }

    #[test]
    fn the_input_method_serves_what_takes_text() {
        // Why, the owner, the open bar's terminal, whether the Overview's
        // search box has the keys, and the target.
        type Case = (
            &'static str,
            InputOwner,
            Option<TerminalId>,
            bool,
            Option<ImeTarget>,
        );
        let bar = Some(TerminalId::from(2));
        let cases: [Case; 11] = [
            (
                "a terminal",
                InputOwner::Terminal(t1()),
                None,
                false,
                on(t1()),
            ),
            (
                "while composing",
                InputOwner::Ime(t1()),
                None,
                false,
                on(t1()),
            ),
            (
                "the search bar",
                InputOwner::Mode,
                bar,
                false,
                Some(ImeTarget::SearchBar(TerminalId::from(2))),
            ),
            ("another keyboard mode", InputOwner::Mode, None, false, None),
            (
                "the Overview's search box",
                InputOwner::Overview,
                None,
                true,
                Some(ImeTarget::OverviewSearch),
            ),
            (
                "the rest of the Overview",
                InputOwner::Overview,
                None,
                false,
                None,
            ),
            ("dialog", InputOwner::Dialog, bar, true, None),
            (
                "menu mode",
                InputOwner::Menu(Over::Panes),
                None,
                false,
                None,
            ),
            (
                "menu mode over the Overview",
                InputOwner::Menu(Over::Overview),
                None,
                true,
                None,
            ),
            ("nobody", InputOwner::Nobody, None, false, None),
            (
                "nobody, a box with keys",
                InputOwner::Nobody,
                None,
                true,
                None,
            ),
        ];
        for (why, owner, bar, box_has_keys, want) in cases {
            assert_eq!(target_of(owner, bar, box_has_keys, None), want, "{why}");
        }
    }

    #[test]
    fn the_overview_serves_its_preview_while_the_preview_has_the_keys() {
        // Why, the owner, whether the search box has the keys, the typing
        // target, and the target.
        type Case = (
            &'static str,
            InputOwner,
            bool,
            Option<TerminalId>,
            Option<ImeTarget>,
        );
        let nine = TerminalId::from(9);
        let typing = Some(nine);
        let cases: [Case; 6] = [
            (
                "the preview has the keys",
                InputOwner::Overview,
                false,
                typing,
                Some(ImeTarget::Preview(nine)),
            ),
            (
                "the list has the keys",
                InputOwner::Overview,
                false,
                None,
                None,
            ),
            (
                "the search box has the keys",
                InputOwner::Overview,
                true,
                None,
                Some(ImeTarget::OverviewSearch),
            ),
            (
                "menu mode over the Overview",
                InputOwner::Menu(Over::Overview),
                false,
                typing,
                None,
            ),
            ("dialog", InputOwner::Dialog, false, typing, None),
            (
                "a terminal: the typing target is the Overview's",
                InputOwner::Terminal(t1()),
                false,
                typing,
                on(t1()),
            ),
        ];
        for (why, owner, box_has_keys, typing, want) in cases {
            assert_eq!(target_of(owner, None, box_has_keys, typing), want, "{why}");
        }
    }

    #[test]
    fn ime_is_allowed_only_with_a_target() {
        assert!(allowed(true, true, on(t1())));
        assert!(allowed(true, true, Some(ImeTarget::OverviewSearch)));
        assert!(!allowed(false, true, on(t1())), "setting off");
        assert!(!allowed(true, false, on(t1())), "not focused");
        assert!(!allowed(true, true, None), "nothing takes text");
    }

    #[test]
    fn a_field_is_told_normal_text_and_a_terminal_terminal_text() {
        assert_eq!(
            ImeTarget::Terminal(t1()).purpose(),
            egui::IMEPurpose::Terminal
        );
        assert_eq!(
            ImeTarget::SearchBar(t1()).purpose(),
            egui::IMEPurpose::Normal
        );
        assert_eq!(
            ImeTarget::OverviewSearch.purpose(),
            egui::IMEPurpose::Normal
        );
        assert_eq!(
            ImeTarget::Preview(t1()).purpose(),
            egui::IMEPurpose::Terminal,
            "the preview types into a terminal"
        );
    }

    #[test]
    fn menu_mode_disallows_ime() {
        let owner = InputOwner::Menu(Over::Panes);
        assert!(!allowed(true, true, target_of(owner, None, false, None)));
        // Menu mode starting while composing ends the preedit and asks for an interrupt.
        let term = TerminalId::from(1);
        let mut v = view(20, 4, 3, 1);
        let mut ime = composing("ni", term, &mut v);
        let allowed_now = allowed(true, true, target_of(owner, None, false, None));
        assert_eq!(ime.boundary(on(term), allowed_now), on(term));
        assert!(!ime.showing());
        assert!(ime.take_interrupt());
    }

    #[test]
    fn a_preedit_shows_only_in_its_own_target() {
        let mut ime = ImeUi::default();
        assert_eq!(ime.route(&preedit("ni")), ImeStep::Start);
        ime.target = Some(ImeTarget::SearchBar(t1()));
        let shown = |ime: &ImeUi, t| ime.preedit_in(t).map(|p| p.text.clone());
        assert_eq!(
            shown(&ime, ImeTarget::SearchBar(t1())).as_deref(),
            Some("ni")
        );
        assert_eq!(shown(&ime, ImeTarget::OverviewSearch), None);
        assert_eq!(shown(&ime, ImeTarget::Terminal(t1())), None);
        assert_eq!(ime.end(), Some(ImeTarget::SearchBar(t1())));
        assert_eq!(shown(&ime, ImeTarget::SearchBar(t1())), None);
    }

    #[test]
    fn keys_do_not_leak_during_preedit() {
        let mut ime = ImeUi::default();
        // No composition: keys and text pass.
        assert_eq!(
            ime.route(&key_event(Key::A, true, false, Modifiers::NONE)),
            ImeStep::Pass
        );
        assert_eq!(ime.route(&text("a")), ImeStep::Pass);
        // An Ime event is always taken.
        assert_eq!(ime.route(&preedit("")), ImeStep::Consumed);
        assert_eq!(ime.route(&preedit("ni")), ImeStep::Start);
        let repeat = Event::Key {
            key: Key::A,
            physical_key: Some(Key::A),
            pressed: true,
            repeat: true,
            modifiers: Modifiers::NONE,
        };
        let routed: Vec<ImeStep> = [
            key_event(Key::A, true, false, Modifiers::NONE),
            repeat,
            text("a"),
            key_event(Key::A, false, false, Modifiers::NONE),
            commit("你"),
            key_event(Key::B, true, false, Modifiers::NONE),
            text("b"),
        ]
        .iter()
        .map(|ev| ime.route(ev))
        .collect();
        assert_eq!(
            routed,
            [
                ImeStep::Consumed,
                ImeStep::Consumed,
                ImeStep::Consumed,
                // A release goes on to the key router.
                ImeStep::Pass,
                ImeStep::Commit("你".to_owned()),
                ImeStep::Pass,
                ImeStep::Pass,
            ]
        );
        // Other events never belong to the input method.
        assert_eq!(ime.route(&preedit("ni")), ImeStep::Start);
        assert_eq!(ime.route(&Event::WindowFocused(false)), ImeStep::Pass);
        assert_eq!(ime.route(&Event::Paste("x".into())), ImeStep::Pass);
    }

    #[test]
    fn key_target_change_interrupts_and_clears() {
        let (t1, t2) = (TerminalId::from(1), TerminalId::from(2));
        let mut v = view(20, 4, 3, 1);
        // (old target, new target, preedit showing) → overlay to remove
        for (old, new, showing, ends) in [
            (t1, Some(t2), true, Some(t1)),
            (t1, None, true, Some(t1)),
            (t1, Some(t1), true, None),
            (t1, Some(t2), false, None),
        ] {
            let mut ime = if showing {
                composing("ni", old, &mut v)
            } else {
                ImeUi::default()
            };
            let new = new.map(ImeTarget::Terminal);
            let ends = ends.map(ImeTarget::Terminal);
            assert_eq!(ime.boundary(new, true), ends, "{old:?} {new:?}");
            assert_eq!(ime.showing(), showing && ends.is_none());
            // The interrupt is asked for once, and only when a preedit ended.
            assert_eq!(ime.take_interrupt(), ends.is_some());
            assert!(!ime.take_interrupt());
            v.set_preedit(None);
        }
        // After the change, keys reach the new terminal again.
        let mut ime = composing("ni", t1, &mut v);
        assert_eq!(
            ime.route(&key_event(Key::A, true, false, Modifiers::NONE)),
            ImeStep::Consumed
        );
        ime.boundary(on(t2), true);
        assert_eq!(
            ime.route(&key_event(Key::A, true, false, Modifiers::NONE)),
            ImeStep::Pass
        );
        // Ending twice removes nothing more and asks for no second interrupt.
        assert_eq!(ime.boundary(on(t2), true), None);
        assert!(ime.take_interrupt());
        assert!(!ime.take_interrupt());
    }

    #[test]
    fn focus_loss_clears_preedit() {
        let term = TerminalId::from(1);
        let mut v = view(20, 4, 3, 1);
        let mut ime = composing("ni", term, &mut v);
        assert_eq!(row_text(&v, 1), "   ni");
        // Still allowed: the preedit stays.
        assert_eq!(ime.boundary(on(term), true), None);
        assert!(ime.showing());
        // Focus lost: IME is not allowed, the preedit ends and its overlay leaves `term`.
        let gone = ime.boundary(on(term), allowed(true, false, on(term)));
        assert_eq!(gone, on(term));
        assert!(!ime.showing());
        ime.draw(&mut v);
        assert_eq!(row_text(&v, 1), "");
        assert_eq!(
            v.grid.cursor.col, 3,
            "the cursor is back where the program put it"
        );
    }

    #[test]
    fn end_clears_the_preedit_and_interrupts() {
        let term = TerminalId::from(1);
        let mut v = view(20, 4, 3, 1);
        let mut ime = composing("ni", term, &mut v);
        assert_eq!(ime.end(), on(term));
        ime.draw(&mut v);
        assert_eq!(row_text(&v, 1), "");
        assert!(ime.take_interrupt());
        // No composition: a click changes nothing.
        assert_eq!(ime.end(), None);
        assert!(!ime.take_interrupt());
    }
}
