//! Input-method composition in the window. `Event::Ime` goes to what has the keyboard
//! ([`ImeTarget`]): the keyboard's terminal (`key_target`, the scratch terminal when it has the
//! keyboard), the open search bar, the Overview's search box, or the terminal the Overview's
//! preview shows while the preview has the keys. In a terminal the preedit is drawn into its
//! grid (the overlay of [`TermView::set_preedit`](crate::term_view::TermView::set_preedit)) and
//! a commit goes there as `ClientMsg::Text` (typed input; the server encodes it); for the
//! preview, into the screen the preview paints (the window's own view of the terminal, else the
//! streamed one), whose copy shows it through the crop, and a commit goes to the previewed
//! terminal as the preview's typed text does. In a field the field draws the preedit after its
//! text and a commit is typed into it. While a preedit shows no key press, repeat or text
//! reaches the target. Once a frame the window tells egui where the caret is ([`IMEOutput`],
//! purpose `Terminal` or `Normal`) while IME is allowed, or would be if the window had the focus,
//! and nothing otherwise, which turns the platform's IME off. The decisions are pure
//! ([`ImeUi`](crate::ime::ImeUi), [`crate::ime::target_of`], [`crate::ime::allowed`], [`crate::ime::cursor_rect`]); the
//! `ClientApp` methods apply them.

use egui::Event;
use egui::output::IMEOutput;
use witty_protocol::TerminalId;

use super::ClientApp;
use crate::ime::{ImeStep, ImeTarget, allowed, cursor_rect, target_of};
use crate::key_units::KeyUnit;
use crate::term_view::TermView;

impl ClientApp {
    /// Handles a unit of `Event::Ime` (always consumed), and while a preedit shows, consumes
    /// key presses and repeats (with their text) and `Text` (releases pass). The preedit is
    /// drawn into the keyboard's terminal, the screen the preview paints, or by the field that
    /// has the keys; a commit goes to the terminal as `ClientMsg::Text` through `send_text`
    /// (typed input: it returns the terminal to the live screen and clears the selection), to
    /// the previewed terminal as the preview's typed text, or is typed into the field. While
    /// IME is not allowed, what the platform still sends is neither shown nor typed. Nor is what
    /// it sends for a preedit shown in a target that has since lost the keyboard (the
    /// composition ends there at the next unit), up to the frame's output, which carries the
    /// interrupt: winit delivers the end of a composition as a batch (an empty preedit, then the
    /// commit).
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
                // The keyboard's terminal, or the previewed one: the window's
                // own view of it returns to the live screen.
                if let Some(ImeTarget::Terminal(t) | ImeTarget::Preview(t)) = self.ime_target() {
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
        self.ctx.input(|i| i.focused) && self.ime_allowed_with_the_focus()
    }

    /// Whether IME may run while the window has the focus.
    fn ime_allowed_with_the_focus(&self) -> bool {
        let widget = super::panes::terminal_widget_id();
        let focused = self.ctx.memory(|m| m.has_focus(widget));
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
    /// (a new size) or had none, and sets `PlatformOutput::ime` while IME is allowed or only the
    /// window's focus is missing. Otherwise `ime` stays as it is (`None`, or a dialog's text
    /// field's), and egui-winit turns the platform's IME off. A window without the focus gets no
    /// keys, and on X11 off and on again makes the input method forget the language chosen in it.
    /// For a terminal the rect is its grid and the caret its cursor cell; for the preview, the
    /// preview's grid rect (`preview`, the Overview's this frame) and the caret in the copy it
    /// paints (the cursor less the crop's first row and column, so the column follow keeps it
    /// inside). `area` (the panes area) stands in until it has a rect and
    /// a screen, and for a field until the field is drawn later in the frame
    /// ([`Self::ime_field_drawn`]). Allocates only as the preview's copy does.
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
        // Taken every frame, so an interrupt asked for while IME was off is not sent later. Every
        // frame that can ask for one reaches this call, so it goes out once, in the frame that asked.
        let interrupt = self.ime.take_interrupt();
        self.ime.clear_output_for();
        let Some(target) = target.filter(|_| self.ime_allowed_with_the_focus()) else {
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
        self.ime.set_output_for(target);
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

    /// The part of a terminal's grid its pane shows and its drawn cursor cell (the caret while
    /// composing), kept on the grid as it is drawn and moved into the shown part when a terminal
    /// larger than its pane has it past the pane's edge; `None` until it has a rect and a screen.
    fn terminal_caret(&self, t: TerminalId) -> Option<(egui::Rect, egui::Rect)> {
        let (shown, drawn) = (self.shown_of(t)?, self.drawn_of(t)?);
        let g = &self.mirror.term(t)?.grid;
        let col = g.cursor.col.min(g.cols().saturating_sub(1));
        let row = g.cursor.row.min(g.rows().saturating_sub(1));
        let caret = cursor_rect(drawn, self.cell_px, self.ppp, col, row);
        // Each axis kept in `shown`, its far edge first so a caret wider than `shown` keeps its near edge.
        let into = |v: f32, lo: f32, hi: f32| v.min(hi).max(lo);
        let min = egui::pos2(
            into(caret.min.x, shown.min.x, shown.max.x - caret.width()),
            into(caret.min.y, shown.min.y, shown.max.y - caret.height()),
        );
        Some((shown, egui::Rect::from_min_size(min, caret.size())))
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
        if !self.ime.output_is_for(target) {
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
    /// [`ImeUi::preedit_in`](crate::ime::ImeUi::preedit_in). An overlay still in another terminal
    /// leaves it first, and one in a screen the preview no longer paints (streamed to own or
    /// back) leaves that.
    fn ime_redraw(&mut self) {
        let target = self.ime_target();
        if let Some(old) = self.ime.other_than(target) {
            self.ime_remove(old);
        }
        self.ime.belong_to(target);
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
