//! Mouse input over the panes: focus on click, selection (click, drag,
//! double-click word, triple-click line, Ctrl+Alt+drag block), mouse reporting to programs that
//! ask for it (Shift forces a selection instead; select mode keeps the wheel and motion from its
//! terminal's program), the wheel, and routing
//! presses and motion to the drags (separators and the activity panel's
//! edge in `drags`, the scratch terminal's bottom edge in `scratch`,
//! scrollbar thumbs: a press on a pane's scrollbar lane is the bar's, see
//! `scrollbar`), and the pointer's cell and Ctrl to the link under it
//! (`links`; hovering changes nothing a program is told). A Ctrl+click on an
//! armed link is Witty's alone: it opens the link, and neither its press nor
//! its release reaches the program or starts a selection. The scratch
//! terminal, when shown, is the topmost pane. A click on an image is Witty's
//! too, and a drag from one is not (`image_click`).
//!
//! A release the window does not see (a lost release, a focus loss, a dialog
//! or the Overview over the panes) ends every drag and releases every held
//! press as the release would; a focus loss counts where its event falls
//! among the presses (a press before it ends, a press after it starts its
//! drag). The selection drag settles as its release would: a drag is offered
//! as PRIMARY, an empty click is cleared, and a word span still on its way is
//! offered when it arrives. Only select mode taking over ends it unsettled.
//!
//! A selection drag held past its pane's top or bottom edge keeps scrolling
//! its terminal, the pointer still or gone from the window (`select_drag`).
//!
//! `report` holds the mouse reports sent to programs and the release of held
//! presses; `hit` the hit tests (the layer, pane, separator and cell under the
//! pointer); `select_drag` the selection drag's head and edge auto-scroll.

mod hit;
mod report;
mod select_drag;

use egui::{Event, LayerId, Modifiers, MouseWheelUnit, PointerButton, Pos2, Vec2};
use witty_protocol::{MouseKind, TabId};

pub(super) use self::hit::covers_panes;
use self::report::{REPORTED_BUTTONS, button_number, released_in};
use super::ClientApp;
use crate::panes::drag_ratio;
use crate::paste_check::PasteKind;
use crate::pointer::ReportedPress;
use crate::pointer::{WheelAction, middle_paste_target, motion_reported, press_kind, wheel_action};
use crate::selection::{CopyTarget, SelKind, Selection};

/// Mouse report button for "no button held" on motion events.
const NO_BUTTON: u8 = 3;

impl ClientApp {
    /// Handles this frame's pointer events. `layer` is the panes' layer; a
    /// press over anything drawn above it (a menu, a popup) is not ours.
    pub(super) fn pointer(&mut self, layer: LayerId) {
        let (time, mods, hover, primary_down, down) = self.ctx.input(|i| {
            (
                i.time,
                i.modifiers,
                i.pointer.hover_pos(),
                i.pointer.primary_down(),
                REPORTED_BUTTONS.map(|b| i.pointer.button_down(b)),
            )
        });
        let covered = covers_panes(self.input_owner());
        self.release_lost_presses(down, covered, mods);
        if covered {
            self.end_drags_as_released();
            self.drop_link_hover();
            return;
        }
        // A lost release ends every drag as its release would. A release in
        // this pass is left to its event, in order after any motion before
        // it (egui already counts that button as up).
        let released = released_in(&self.events, PointerButton::Primary);
        if !primary_down && !released {
            self.end_drags_as_released();
            // A Ctrl+click whose release was lost: no later release is its.
            self.link_press = false;
            self.forget_image_press();
        }
        // Pressing or releasing Ctrl with the pointer still arms or disarms the link under it.
        self.link_ctrl(mods.ctrl);
        let events = self.take_events();
        for ev in &events {
            match ev {
                Event::PointerButton {
                    pos,
                    button,
                    pressed: true,
                    modifiers,
                } => self.press(*pos, *button, *modifiers, time, layer),
                Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    modifiers,
                } => self.release(*pos, *button, *modifiers, layer),
                Event::MiddleClickPaste { pos, text } => {
                    self.middle_paste(*pos, text, mods, layer);
                }
                Event::PointerMoved(pos) => self.moved(*pos, mods, layer),
                Event::PointerGone => self.drop_link_hover(),
                Event::WindowFocused(false) => {
                    self.lose_pointer(mods);
                    self.drop_link_hover();
                }
                Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    ..
                } => {
                    if let Some(pos) = hover {
                        self.wheel(pos, *unit, *delta, *modifiers, layer);
                    }
                }
                _ => {}
            }
        }
        self.put_back_events(events);
        self.auto_scroll_selection(time);
        self.resize_cursor(hover, layer);
        self.link_cursor();
        self.image_cursor(hover, layer);
    }

    fn press(
        &mut self,
        pos: Pos2,
        button: PointerButton,
        mods: Modifiers,
        time: f64,
        layer: LayerId,
    ) {
        // A held button pressed again was released unseen: its press gets
        // its release first, so a button is never held twice.
        if let Some(btn) = button_number(button) {
            self.release_reported(usize::from(btn), None, mods);
        }
        if button == PointerButton::Primary {
            self.link_press = false;
            self.forget_image_press();
        }
        if !self.on_panes(pos, layer) {
            return;
        }
        if button == PointerButton::Primary && self.start_edge_drag(pos) {
            return;
        }
        if button == PointerButton::Primary && self.start_panel_drag(pos) {
            return;
        }
        if button == PointerButton::Primary
            && let Some(sep) = self.separator_at(pos)
            && let Some(tab) = self.active_tab_id()
        {
            self.pointer.start_sep_drag(sep, tab);
            return;
        }
        if button == PointerButton::Primary && self.press_lane(pos) {
            return;
        }
        let Some((term, _)) = self.pane_at(pos) else {
            return;
        };
        self.end_select_mode_on_press();
        self.ime_pointer_press();
        self.give_keyboard(term);
        // Beside a terminal drawn smaller than its pane, a press only focuses the pane, and clears
        // the selection where a press in a pane's margin would start a new one.
        if self.beside_terminal(term, pos) {
            if button == PointerButton::Primary && !self.reporting(term, mods) {
                self.selection.clear();
            }
            return;
        }
        let Some(btn) = button_number(button) else {
            return;
        };
        let Some(cell) = self.cell(term, pos) else {
            return;
        };
        // Ctrl+click on an armed link opens it; Shift keeps its selection meaning. As for any click
        // on a pane, select mode and a preedit end and the pane takes focus (above).
        if button == PointerButton::Primary
            && mods.ctrl
            && !mods.shift
            && let Some(hover) = self.armed_link_at(term, cell).cloned()
        {
            self.activate_link(hover);
            self.link_press = true;
            // It ends a click count, so the next click on this cell is a single click.
            self.pointer.forget_clicks();
            return;
        }
        if button == PointerButton::Primary && self.press_image(term, cell, pos, mods) {
            return;
        }
        // The pane menu opens on a path or an image, so its press is Witty's (see `target_menu`).
        if button == PointerButton::Secondary && self.target_menu_in(term) {
            return;
        }
        if self.reporting(term, mods) {
            self.report(term, MouseKind::Press, btn, cell, mods);
            self.pointer.hold(ReportedPress {
                term,
                button: btn,
                cell,
            });
            return;
        }
        if button != PointerButton::Primary {
            return; // right-click opens the pane menu (see `panes`)
        }
        let Some(at) = self.pos_of(term, cell) else {
            return;
        };
        let mut sel = Selection::new(term, at);
        self.selection.forget_span();
        sel.kind = press_kind(self.pointer.click(time, at), mods);
        if sel.kind == SelKind::Word {
            self.request_span(term, at);
        }
        self.selection.set(Some(sel));
        self.pointer.start_selection_drag(term);
        self.drop_link_hover();
    }

    fn release(&mut self, pos: Pos2, button: PointerButton, mods: Modifiers, layer: LayerId) {
        // The release of a Ctrl+click that opened a link is Witty's too.
        if button == PointerButton::Primary && std::mem::take(&mut self.link_press) {
            return;
        }
        let image_click = if button == PointerButton::Primary {
            self.take_image_click(pos, mods)
        } else {
            None
        };
        let selection_drag = if button == PointerButton::Primary {
            self.end_drags()
        } else {
            None
        };
        if let Some(btn) = button_number(button) {
            self.release_reported(usize::from(btn), Some(pos), mods);
        }
        if selection_drag.is_some() {
            self.settle_selection(Some((pos, layer)));
        }
        if let Some(press) = image_click {
            self.click_image(press, pos, mods);
        }
    }

    /// The window lost focus: no release after it reaches the window. Every
    /// held press is released, and every drag ends as its release would.
    fn lose_pointer(&mut self, mods: Modifiers) {
        // With `all`, each held press is released whatever `down` says.
        self.release_lost_presses([true; REPORTED_BUTTONS.len()], true, mods);
        self.end_drags_as_released();
        // A Ctrl+click whose release is lost: no later release is its.
        self.link_press = false;
        self.forget_image_press();
    }

    /// Ends every drag as a primary release would, where no release is seen:
    /// a selection drag that ended settles ([`Self::settle_selection`]).
    fn end_drags_as_released(&mut self) {
        if self.end_drags().is_some() {
            self.settle_selection(None);
        }
    }

    /// Settles the selection whose drag ended. `at` is the release's point
    /// and the panes' layer, if a release was seen.
    fn settle_selection(&mut self, at: Option<(Pos2, LayerId)>) {
        match self.selection.current().cloned() {
            // A click, no drag: its press dropped the link under the pointer, so a seen release
            // asks again, and a Ctrl+click without moving finds it armed.
            Some(sel) if sel.is_empty() => {
                self.selection.clear();
                if let Some((pos, layer)) = at {
                    self.link_pointer_at(pos, layer);
                }
            }
            // The word span is not here yet; its answer offers the text.
            Some(_) if self.selection.span_pending() => {}
            // The selection settled: offer it as PRIMARY.
            Some(sel) => self.request_text(&sel, CopyTarget::Primary),
            None => {}
        }
    }

    /// Pastes PRIMARY into the pane under `pos`, unless its program asked
    /// for mouse reports (Shift forces it).
    fn middle_paste(&mut self, pos: Pos2, text: &str, mods: Modifiers, layer: LayerId) {
        if !self.on_panes(pos, layer) {
            return;
        }
        let Some((term, _)) = self.pane_at(pos) else {
            return;
        };
        let reporting = self.reporting(term, Modifiers::NONE);
        if middle_paste_target(reporting, mods.shift) {
            self.paste_to(term, text, PasteKind::Plain);
        }
    }

    fn moved(&mut self, pos: Pos2, keymods: Modifiers, layer: LayerId) {
        // A drag belongs to its tab or terminal: with it gone (or another tab
        // shown) the drag is over (a separator's last ratio goes to its own
        // tab) and this move routes normally.
        self.end_orphaned_drags();
        self.image_press_moved(pos, keymods);
        if self.drag_edge(pos) || self.drag_panel(pos) || self.drag_scroll(pos) {
            return;
        }
        if let Some(drag) = self.pointer.sep_drag() {
            let ratio = drag_ratio(&drag.sep, (pos.x, pos.y));
            self.pointer.sep_dragged_to(ratio);
            self.set_ratio(&drag.sep, ratio);
            return;
        }
        if let Some(term) = self.pointer.selection_drag() {
            self.extend_selection(term, pos);
            return;
        }
        // With buttons held, motion goes to the lowest one's terminal.
        let held = self.pointer.lowest_held();
        // A button held for the program is its drag: no link is asked about meanwhile. Asking
        // about a link changes nothing the program is told below.
        if held.is_none() {
            if self.over_media_card(pos) {
                return;
            }
            self.link_pointer_at(pos, layer);
        }
        let target = match held {
            Some(r) => Some((r.term, r.button)),
            None => self.pane_at(pos).map(|(t, _)| (t, NO_BUTTON)),
        };
        let Some((term, button)) = target else { return };
        let Some(mode) = self.mirror.term(term).map(|v| v.modes.mouse) else {
            return;
        };
        let select_mode = self.select_mode_in(term);
        if !motion_reported(mode, held.is_some(), keymods.shift, select_mode) {
            return;
        }
        let last = held.map_or(self.pointer.last_report_cell(), |r| Some(r.cell));
        if let Some(cell) = self.cell(term, pos)
            && last != Some(cell)
        {
            // The cell is reported to `term`: each press held there ends here.
            self.pointer.motion_reported(term, cell);
            self.report(term, MouseKind::Move, button, cell, keymods);
        }
    }

    fn wheel(
        &mut self,
        pos: Pos2,
        unit: MouseWheelUnit,
        delta: Vec2,
        keymods: Modifiers,
        layer: LayerId,
    ) {
        if !self.on_panes(pos, layer) {
            return;
        }
        let Some((term, _)) = self.pane_at(pos) else {
            return;
        };
        let Some(v) = self.mirror.term(term) else {
            return;
        };
        let modes = v.modes;
        let cell_h_points = (self.cell_px.1 / self.ppp).max(1.0);
        let notches = match unit {
            MouseWheelUnit::Line => delta.y,
            MouseWheelUnit::Page => delta.y * f32::from(v.grid.rows().max(1)),
            MouseWheelUnit::Point => delta.y / cell_h_points,
        };
        let n = self.pointer.wheel(notches);
        let select_mode = self.select_mode_in(term);
        match wheel_action(modes, keymods.shift, select_mode, n) {
            Some(WheelAction::Report { up, count }) => {
                self.report_wheel(term, pos, up, count.min(100), keymods);
            }
            Some(WheelAction::AlternateScroll { up, count }) => {
                self.report_wheel(term, pos, up, count.min(300), keymods);
            }
            Some(WheelAction::Scroll(delta)) => {
                self.scroll(term, Some(delta));
                self.select_mode_wheel(term);
            }
            None => {}
        }
    }

    pub(super) fn active_tab_id(&self) -> Option<TabId> {
        self.mirror.active_tab_id()
    }
}
