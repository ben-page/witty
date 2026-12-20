//! Select and copy source lines without their diff gutters. A drag or Shift selection
//! in a split stays on one side. Its endpoints are indexes into the original patch.

use super::{Pair, Patch, Reveal, Selection, Side, Viewer};
use egui::{Event, EventFilter, Key, Modifiers, PointerButton, Response, Ui};

impl Pair {
    fn on(self, side: Side) -> Option<usize> {
        match (self, side) {
            (Self::Wide(i), Side::Wide) => Some(i),
            (Self::Sides(old, _), Side::Old) => old,
            (Self::Sides(_, new), Side::New) => new,
            _ => None,
        }
    }
}

impl Selection {
    pub(super) fn contains(self, side: Side, i: usize) -> bool {
        self.side == side && (self.anchor.min(self.row)..=self.anchor.max(self.row)).contains(&i)
    }

    fn copy(self, patch: &Patch, ui: &Ui) {
        let mut output = String::new();
        let mut separator = "";
        for i in self.anchor.min(self.row)..=self.anchor.max(self.row) {
            let line = &patch.rows[i];
            if self.side != Side::Wide && patch.split[line.split].on(self.side) != Some(i) {
                continue;
            }
            output.push_str(separator);
            output.push_str(&patch.original[line.raw.start + line.prefix..line.raw.end]);
            separator = if patch.original[line.raw.end..].starts_with("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
        }
        ui.ctx().copy_text(output);
    }

    fn context_menu(
        self,
        response: &Response,
        patch: &Patch,
        viewer: &mut Viewer,
        c: &crate::chrome::ChromeColors,
    ) {
        super::super::context::popup(response, c, |ui| {
            viewer.picks.menu(ui, patch, self, viewer.split);
            let label = if self.anchor == self.row {
                "Copy line"
            } else {
                "Copy lines"
            };
            if ui.button(label).clicked() {
                self.copy(patch, ui);
                ui.close();
            }
        });
    }
}

fn adjacent(p: &Patch, row: usize, side: Side, up: bool, split: bool) -> Option<(Side, usize)> {
    let step = |i: usize| if up { i.checked_sub(1) } else { Some(i + 1) };
    let lane = match side {
        Side::Old => &p.before,
        Side::New => &p.after,
        Side::Wide if split => {
            return match *p.split.get(step(p.rows[row].split)?)? {
                Pair::Wide(next) => Some((side, next)),
                Pair::Sides(old, new) => new
                    .map(|i| (Side::New, i))
                    .or_else(|| old.map(|i| (Side::Old, i))),
            };
        }
        Side::Wide => return step(row).filter(|&i| i < p.rows.len()).map(|i| (side, i)),
    };
    let i = lane.partition_point(|&line| line < row);
    Some((side, *lane.get(step(i)?)?))
}

// Row slots never exceed the 100,000-row budget and are exactly representable in f32.
// Negative drag coordinates saturate at the first row.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation
)]
fn drag_slot(r: &Response, slot: usize) -> Option<usize> {
    let y = r.interact_pointer_pos()?.y;
    Some((slot as f32 + (y - r.rect.top()) / r.rect.height()) as usize)
}

impl Viewer {
    fn arrows(&mut self, ui: &Ui, p: &Patch, r: &Response, side: Side, row: usize) {
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                r.id,
                EventFilter {
                    vertical_arrows: true,
                    ..EventFilter::default()
                },
            );
        });
        for (key, up) in [(Key::ArrowUp, true), (Key::ArrowDown, false)] {
            if !ui.input_mut(|input| input.consume_key(Modifiers::NONE, key)) {
                continue;
            }
            if let Some((lane, next)) = adjacent(p, row, side, up, self.split) {
                self.select(p, next, lane, ui.input(|input| input.modifiers.shift));
                ui.memory_mut(|m| m.request_focus(ui.scope_id().with((lane, next))));
                let distance = if self.split {
                    p.rows[row].split.abs_diff(p.rows[next].split)
                } else {
                    1
                };
                let offset =
                    f32::from(u16::try_from(distance).unwrap_or(u16::MAX)) * r.rect.height();
                let y = if up {
                    r.rect.top() - offset
                } else {
                    r.rect.bottom() + offset
                };
                if !ui.clip_rect().y_range().contains(y) {
                    self.reveal = Some(Reveal::Center(p.rows[next].span.start));
                }
            }
        }
    }

    pub(super) fn input(
        &mut self,
        ui: &Ui,
        p: &Patch,
        response: &Response,
        side: Side,
        i: usize,
        c: &crate::chrome::ChromeColors,
    ) {
        if !ui.is_enabled() {
            return;
        }
        if response.has_focus()
            && let Some(selected) = self.selected.filter(|selected| selected.contains(side, i))
        {
            self.picks.space(ui, p, selected, self.split);
        }
        if response.clicked() || response.drag_started_by(PointerButton::Primary) {
            self.select(p, i, side, ui.input(|input| input.modifiers.shift));
            response.request_focus();
        } else if response.secondary_clicked()
            && !self.selected.is_some_and(|s| s.contains(side, i))
        {
            self.select(p, i, side, false);
        }
        if response.dragged_by(PointerButton::Primary) {
            let slot = if self.split { p.rows[i].split } else { i };
            let total = if self.split {
                p.split.len()
            } else {
                p.rows.len()
            };
            if let Some(at) = drag_slot(response, slot)
                && let Some(end) = p.visible(at.min(total - 1), self.split).on(side)
            {
                self.select(p, end, side, true);
            }
        }
        if let Some(selection) = self.selected
            && selection.contains(side, i)
        {
            if response.has_focus() {
                if ui.input(|input| input.events.contains(&Event::Copy)) {
                    selection.copy(p, ui);
                }
                self.arrows(ui, p, response, side, selection.row);
            }
            selection.context_menu(response, p, self, c);
        }
    }
}
