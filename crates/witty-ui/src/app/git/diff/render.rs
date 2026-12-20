//! A shared viewport keeps old and new rows aligned. Both halves scroll horizontally
//! together. Only the visible slices are laid out, with the same atlas lifetime as Witty's
//! other cached chrome text.

use super::{
    Kind, Pair, Patch, Reveal, Side, Viewer,
    layout::{Cell, Gutter, marker, tint},
};
use crate::chrome::ChromeColors;
use crate::galley_cache::{AtlasState, LayoutCache, LayoutKey};
use egui::{
    Color32, FontId, Galley, Rect, Response, ScrollArea, Sense, Stroke, StrokeKind, Ui, WidgetInfo,
    pos2, vec2,
};
use std::ops::Range;
use std::sync::Arc;

#[derive(PartialEq, Eq, Hash)]
struct Key {
    row: usize,
    side: Side,
    gutter: Gutter,
    span: Range<usize>,
    whitespace: bool,
    results: Option<u64>,
    active: Option<Range<usize>>,
}

#[derive(Default)]
pub(super) struct Cache {
    theme: Option<ChromeColors>,
    galleys: LayoutCache<Arc<Galley>, Key>,
}

struct Grid<'a> {
    patch: &'a Patch,
    c: &'a ChromeColors,
    font: FontId,
    advance: f32,
    gutter: Gutter,
    height: f32,
}

// Scroll coordinates are nonnegative, bounded by the preview's byte and row budgets.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn index(offset: f32, step: f32) -> usize {
    (offset.max(0.0) / step) as usize
}

// Even one-column precision in egui's f32 points is sufficient for a very long line.
#[allow(clippy::cast_precision_loss)]
fn points(n: usize, step: f32) -> f32 {
    n as f32 * step
}

impl Grid<'_> {
    fn gutter_width(&self, side: Side) -> f32 {
        points(self.gutter.columns(side), self.advance)
    }

    fn layout(&self, ui: &Ui, viewer: &mut Viewer, key: Key, fill: Color32) -> Arc<Galley> {
        let cell = Cell {
            patch: self.patch,
            gutter: self.gutter,
            row: &self.patch.rows[key.row],
            side: key.side,
            c: self.c,
            fill,
            font: &self.font,
            find: &viewer.find,
            whitespace: viewer.whitespace,
        };
        let fit = LayoutKey {
            fetch: self.patch.digest,
            wrap_width: f32::INFINITY,
            ppp: ui.pixels_per_point(),
            font: self.font.clone(),
            color: fill,
        };
        let span = key.span.clone();
        viewer
            .cache
            .galleys
            .get_or_layout(key, fit, || ui.painter().layout_job(cell.job(span)))
            .clone()
    }

    fn background(&self, ui: &Ui, r: &Response, kind: Kind, selected: bool) -> Color32 {
        let c = self.c;
        let fill = match kind {
            Kind::Added | Kind::Removed => {
                let strength = if selected {
                    0.34
                } else if r.hovered() {
                    0.29
                } else {
                    0.23
                };
                tint(kind, c, strength)
            }
            _ if selected => c.well,
            _ if r.hovered() => c.hover,
            Kind::Hunk | Kind::Header => c.well,
            Kind::Text | Kind::Note | Kind::Combined => c.field,
        };
        let painter = ui.painter();
        painter.rect_filled(r.rect, 0.0, fill);
        if matches!(kind, Kind::Added | Kind::Removed) {
            let mut edge = r.rect;
            edge.set_width(2.5);
            painter.rect_filled(edge, 0.0, marker(kind, c));
        }
        if r.has_focus() || selected {
            painter.rect_stroke(r.rect, 0.0, Stroke::new(1.0, c.accent), StrokeKind::Inside);
        }
        fill
    }

    fn paint(&self, ui: &Ui, viewer: &mut Viewer, i: usize, side: Side, rect: Rect, offset: f32) {
        let row = &self.patch.rows[i];
        let mut rect = rect;
        viewer
            .picks
            .gutter(ui, self.patch, self.c, &mut rect, i, side);
        let sense = if ui.input(egui::InputState::has_touch_screen) {
            Sense::click()
        } else {
            Sense::click_and_drag()
        };
        let r = ui.interact(rect, ui.scope_id().with((side, i)), sense);
        viewer.input(ui, self.patch, &r, side, i, self.c);
        let selected = viewer.selected.is_some_and(|s| s.contains(side, i));
        let fill = self.background(ui, &r, row.kind, selected);
        let gutter = if row.target.is_some() || row.kind == Kind::Hunk {
            self.gutter_width(side)
        } else {
            0.0
        };
        let first = index(offset - gutter, self.advance);
        let last = index(offset + rect.width() - gutter, self.advance) + 1;
        let (span, start) = self.patch.window(row, first, last);
        let key = Key {
            row: i,
            side,
            gutter: self.gutter,
            span,
            whitespace: viewer.whitespace,
            results: viewer.find.shown.then_some(viewer.find.revision),
            active: viewer
                .find
                .active()
                .filter(|hit| row.span.contains(&hit.start)),
        };
        let galley = self.layout(ui, viewer, key, fill);
        r.widget_info(|| {
            let label = match row.kind {
                Kind::Added => "Added",
                Kind::Removed => "Removed",
                Kind::Hunk => "Hunk",
                Kind::Header => "Header",
                Kind::Note => "Note",
                Kind::Combined => "Combined",
                Kind::Text => match side {
                    Side::Old => "Before",
                    Side::New => "After",
                    Side::Wide => "Line",
                },
            };
            WidgetInfo::selected(
                egui::Role::Button,
                ui.is_enabled(),
                selected,
                format!("{label} {}", galley.text()),
            )
        });
        let shift = if start == 0 {
            0.0
        } else {
            gutter + points(start, self.advance)
        };
        let pos = pos2(
            rect.left() + 4.0 + shift - offset,
            rect.center().y - galley.size().y * 0.5,
        );
        ui.painter()
            .with_clip_rect(rect.intersect(ui.clip_rect()))
            .galley(pos, galley, self.c.text);
    }

    fn viewport(&self, ui: &mut Ui, viewer: &mut Viewer, view: Rect) {
        let p = self.patch;
        let total = if viewer.split {
            p.split.len()
        } else {
            p.rows.len()
        };
        let extra = if viewer.split {
            (self.gutter_width(Side::Old) + view.width() * 0.5).max(self.gutter_width(Side::Wide))
        } else {
            self.gutter_width(Side::Wide)
        };
        let width = points(p.width, self.advance) + extra + 12.0 + viewer.picks.width();
        let origin = ui.max_rect().min;
        ui.set_min_size(vec2(width.max(view.width()), points(total, self.height)));
        let first = index(view.top(), self.height);
        let last = index(view.bottom(), self.height) + 1;
        let mut hovered = None;
        for n in first..last.min(total) {
            let y = origin.y + points(n, self.height);
            let rect = Rect::from_min_size(
                pos2(origin.x + view.left(), y),
                vec2(view.width(), self.height),
            );
            let pair = p.visible(n, viewer.split);
            if ui.rect_contains_pointer(rect) {
                hovered = match pair {
                    Pair::Wide(i) => Some(i),
                    Pair::Sides(old, new) => old.or(new),
                };
            }
            if n == first {
                viewer.top = match pair {
                    Pair::Wide(i) => i,
                    Pair::Sides(old, new)
                        if viewer.selected.is_some_and(|s| s.side == Side::New) =>
                    {
                        new.or(old).unwrap_or_default()
                    }
                    Pair::Sides(old, new) => old.or(new).unwrap_or_default(),
                };
            }
            match pair {
                Pair::Wide(i) => self.paint(ui, viewer, i, Side::Wide, rect, view.left()),
                Pair::Sides(old, new) => {
                    let halves = rect.split_left_right_at_fraction(0.5);
                    for (cell, side, bounds) in
                        [(old, Side::Old, halves.0), (new, Side::New, halves.1)]
                    {
                        if let Some(i) = cell {
                            self.paint(ui, viewer, i, side, bounds, view.left());
                        } else {
                            ui.painter().rect_filled(bounds, 0.0, self.c.field);
                        }
                    }
                    ui.painter().vline(
                        rect.center().x,
                        rect.y_range(),
                        Stroke::new(1.0, self.c.divider),
                    );
                }
            }
        }
        if let Some(index) = hovered.or_else(|| viewer.selected.map(|s| s.row)) {
            let bounds = |i: usize| {
                let n = if viewer.split {
                    p.rows.get(i).map_or(total, |line| line.split)
                } else {
                    i
                };
                origin.y + points(n, self.height)
            };
            viewer.picks.overlay(
                ui,
                p,
                index,
                bounds,
                view.translate(origin.to_vec2()),
                self.c,
            );
        }
    }
}

impl Viewer {
    pub(super) fn rows(&mut self, ui: &mut Ui, patch: &Patch, c: &ChromeColors) {
        if self.cache.theme != Some(*c) {
            self.cache = Cache {
                theme: Some(*c),
                ..Cache::default()
            };
        }
        self.cache.galleys.begin_frame(|| AtlasState::of(ui.ctx()));
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let (advance, height) = ui.fonts_mut(|f| (f.glyph_width(&font, '0'), f.row_height(&font)));
        let grid = Grid {
            patch,
            c,
            font,
            advance: advance.max(1.0),
            gutter: Gutter::new(
                patch.digits,
                ui.available_width() < if self.split { 600.0 } else { 340.0 },
            ),
            height: (height + 3.0).max(18.0),
        };
        let mut area = ScrollArea::both()
            .id_salt("rows")
            .min_scrolled_height(0.0)
            .min_scrolled_width(0.0)
            .animated(false)
            .auto_shrink([false, false]);
        match self.reveal.take() {
            Some(Reveal::Top(row)) => {
                let slot = if self.split {
                    patch.rows[row].split
                } else {
                    row
                };
                area = area.vertical_scroll_offset(points(slot, grid.height));
            }
            Some(Reveal::Center(at)) => {
                let i = patch.rows.partition_point(|r| r.span.end < at);
                if let Some(row) = patch.rows.get(i) {
                    let visible_row = if self.split { row.split } else { i };
                    let side = patch.side(i, self.split);
                    let width = if side == Side::Wide {
                        ui.available_width()
                    } else {
                        ui.available_width() * 0.5
                    };
                    let column = points(patch.column(row, at), grid.advance);
                    let x = if at == row.span.start {
                        0.0
                    } else {
                        column + grid.gutter_width(side) - width * 0.5
                    };
                    let y = points(visible_row, grid.height)
                        - (ui.available_height() - grid.height) * 0.5;
                    area = area.scroll_offset(vec2(x.max(0.0), y.max(0.0)));
                }
            }
            None => {}
        }
        area.show_viewport(ui, |ui, view| grid.viewport(ui, self, view));
        self.cache.galleys.end_frame(|| AtlasState::of(ui.ctx()));
    }
}
