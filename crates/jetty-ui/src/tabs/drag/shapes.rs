//! The shapes a tab drag draws that keep no drag state: the tabs moved around
//! the open slot, the scroll offset that shows the slot, the floating copy,
//! and the slot's outline and colour.

use std::f32::consts::{FRAC_PI_2, PI};

use egui::layers::ShapeIdx;
use egui::{Color32, FontId, Pos2, Rect, Ui, Vec2, pos2, vec2};

use super::Bar;
use crate::chrome::ChromeColors;
use crate::tabs::{TabFace, draw_marker, marker_slot, paint_tab_face};

/// Segments per corner of the open slot's outline.
const CORNER_STEPS: u8 = 4;
/// How opaque the floating copy of a dragged tab is.
const FLOAT_OPACITY: f32 = 0.85;
/// How far the open slot's outline fades from `dim` toward the bar (the
/// mockup's #6b6e76 on a #232428 bar).
const SLOT_FADE: f32 = 0.3;

/// Moves each tab's shapes from where it rests to `drawn_at` its index;
/// the `dragged` tab's go too when `shown` (a drop's order), or are cleared.
pub(super) fn move_tabs(
    ui: &Ui,
    bar: &Bar<'_>,
    dragged: usize,
    shown: bool,
    drawn_at: &dyn Fn(usize) -> Pos2,
) {
    let layer = bar.painter.layer_id();
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(layer);
        for (i, p) in bar.placed.iter().enumerate() {
            let (start, end) = p.shapes;
            if i == dragged && !shown {
                for k in start..end {
                    list.reset_shape(ShapeIdx(k));
                }
                continue;
            }
            let delta = drawn_at(i) - p.rect.min;
            if delta != Vec2::ZERO {
                for k in start..end {
                    list.mutate_shape(ShapeIdx(k), |cs| cs.shape.translate(delta));
                }
            }
        }
    });
}

/// The scroll offset (Scroll style's, now `offset`) that brings `slot`
/// wholly into `view`, the rows' scrolling part; `None` when it is in view.
pub(super) fn offset_to_show(slot: Rect, view: Rect, offset: f32) -> Option<f32> {
    // Half a point of slack: a slot that ends on the edge is in view.
    let delta = if slot.right() > view.right() + 0.5 {
        slot.right() - view.right()
    } else if slot.left() < view.left() - 0.5 {
        slot.left() - view.left()
    } else {
        return None;
    };
    Some((offset + delta).max(0.0))
}

/// Paints the floating copy of a dragged tab at `rect`, a little
/// translucent, on a layer above the bar.
pub(super) fn paint_floating(
    ctx: &egui::Context,
    rect: Rect,
    face: &TabFace<'_>,
    font: &FontId,
    colors: &ChromeColors,
) {
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("jetty-tab-drag"));
    let mut painter = ctx.layer_painter(layer);
    painter.multiply_opacity(FLOAT_OPACITY);
    paint_tab_face(&painter, rect, face, true, font, colors);
    if let Some(m) = &face.marker {
        draw_marker(&painter, marker_slot(rect), m);
    }
}

/// The open slot's outline colour: muted, a little quieter than `dim`.
pub(in crate::tabs) fn slot_color(colors: &ChromeColors) -> Color32 {
    colors.dim.lerp_to_gamma(colors.well, SLOT_FADE)
}

/// The closed outline of `rect` with corners of `radius`, each
/// [`CORNER_STEPS`] segments, clockwise from the top edge; into `out`,
/// which is cleared first.
pub(super) fn rounded_outline(rect: Rect, radius: f32, out: &mut Vec<Pos2>) {
    out.clear();
    let r = radius
        .min(rect.width() / 2.0)
        .min(rect.height() / 2.0)
        .max(0.0);
    // Each corner's centre and the angle its arc starts at.
    let corners = [
        (pos2(rect.right() - r, rect.top() + r), -FRAC_PI_2),
        (pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (pos2(rect.left() + r, rect.bottom() - r), FRAC_PI_2),
        (pos2(rect.left() + r, rect.top() + r), PI),
    ];
    for (centre, start) in corners {
        for k in 0..=CORNER_STEPS {
            let a = start + FRAC_PI_2 * f32::from(k) / f32::from(CORNER_STEPS);
            out.push(centre + r * vec2(a.cos(), a.sin()));
        }
    }
    if let Some(&first) = out.first() {
        out.push(first);
    }
}
