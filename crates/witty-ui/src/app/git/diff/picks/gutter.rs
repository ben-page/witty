//! Pinned checkboxes in the visible rows only. They have independent keyboard focus
//! so selecting lines does not inhibit dragging, copying or opening the source.

use super::{Kind, Patch, Picks, Side};
use crate::chrome::ChromeColors;
use crate::hover::Hover as _;
use egui::{Rect, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};

const WIDTH: f32 = 20.0;

impl Picks {
    pub(in crate::app::git::diff) fn width(&self) -> f32 {
        if self.review.is_some() { WIDTH } else { 0.0 }
    }

    fn checked(&self, p: &Patch, i: usize) -> (bool, bool) {
        if p.rows[i].kind != Kind::Hunk {
            return (self.marks.contains(&i), false);
        }
        let rows = p.hunk_changes(i);
        let (Some(&lo), Some(&hi)) = (rows.first(), rows.last()) else {
            return (false, false);
        };
        let count = self.marks.range(lo..=hi).count();
        (count == rows.len(), count != 0 && count != rows.len())
    }

    pub(in crate::app::git::diff) fn gutter(
        &mut self,
        ui: &Ui,
        p: &Patch,
        c: &ChromeColors,
        rect: &mut Rect,
        i: usize,
        side: Side,
    ) {
        if self.review.is_none() {
            return;
        }
        let mut cell = *rect;
        cell.set_width(WIDTH.min(cell.width()));
        rect.min.x = cell.right();
        let row = &p.rows[i];
        ui.painter().rect_filled(cell, 0., c.git_panel);
        if !matches!(row.kind, Kind::Added | Kind::Removed | Kind::Hunk) {
            return;
        }
        let r = ui.interact(cell, ui.scope_id().with(("pick", side, i)), Sense::click());
        if r.clicked() {
            self.toggle(p, i, side, ui.input(|v| v.modifiers.shift));
        }
        let (checked, partial) = self.checked(p, i);
        let hot = r.has_focus() || r.hovered();
        let color = if hot { c.highlight } else { c.dim };
        let mark = Rect::from_center_size(cell.center(), vec2(13., 13.));
        let painter = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
        let (bg, ink) = if checked || partial {
            (c.highlight, c.highlight_text)
        } else {
            (c.field, color)
        };
        painter.rect_filled(mark, 2., bg);
        painter.rect_stroke(mark, 2., Stroke::new(1., color), StrokeKind::Inside);
        if checked {
            let mid = pos2(mark.center().x - 1., mark.bottom() - 3.);
            painter.line_segment(
                [pos2(mark.left() + 2.5, mark.center().y), mid],
                Stroke::new(1.7, ink),
            );
            painter.line_segment(
                [mid, pos2(mark.right() - 2., mark.top() + 3.)],
                Stroke::new(1.7, ink),
            );
        } else if partial {
            painter.hline(
                mark.shrink(3.).x_range(),
                mark.center().y,
                Stroke::new(1.7, ink),
            );
        }
        if r.has_focus() {
            painter.rect_stroke(
                mark.expand(2.),
                3.,
                Stroke::new(1., c.highlight),
                StrokeKind::Inside,
            );
        }
        r.widget_info(|| {
            let label = if let Some(n) = row.left {
                format!("Select removed line {n}")
            } else if let Some(n) = row.right {
                format!("Select added line {n}")
            } else {
                format!("Select hunk {}", p.hunk(i) + 1)
            };
            WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), checked, label)
        });
        r.hover_text(if row.kind == Kind::Hunk {
            "Select all changes in this hunk"
        } else {
            "Select a line · Shift selects a range"
        });
    }
}
