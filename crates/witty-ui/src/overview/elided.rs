//! One line of text elided with `…` to the room it has, the one way the
//! Overview cuts a text: a row's, the preview's heading, the search box's
//! hint. A text whose `…` does not fit is not drawn.

use std::sync::Arc;

use egui::text::{LayoutJob, TextWrapping};
use egui::{Color32, FontId, Galley, Painter, Rect, Vec2, pos2};

/// `text` laid out in `room`, its end elided with `…`; `None` where not even
/// the `…` fits.
pub(super) fn lay_out(
    painter: &Painter,
    text: &str,
    room: f32,
    (font, color): (&FontId, Color32),
) -> Option<Arc<Galley>> {
    let room = room.max(0.0);
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font.clone(), color);
    job.wrap = TextWrapping::truncate_at_width(room);
    // egui always lays out one glyph, however narrow the room. It rounds the
    // room to a whole point and reports no more than that, so a text that fits
    // may report half a point more than its room and be drawn up to a point
    // past it.
    Some(painter.layout_job(job)).filter(|g| g.size().x <= room.round())
}

/// Paints `text` from `x`, centred on `y`, elided to stop at `end` (see
/// [`lay_out`]); returns the rect it took, empty at `x` where nothing was
/// painted.
pub(super) fn paint(
    painter: &Painter,
    text: &str,
    x: f32,
    end: f32,
    y: f32,
    style: (&FontId, Color32),
) -> Rect {
    lay_out(painter, text, end - x, style).map_or_else(
        || Rect::from_min_size(pos2(x, y), Vec2::ZERO),
        |galley| place(painter, galley, x, y, style.1),
    )
}

/// Paints `galley` from `x`, centred on `y`; returns the rect it took.
pub(super) fn place(
    painter: &Painter,
    galley: Arc<Galley>,
    x: f32,
    y: f32,
    color: Color32,
) -> Rect {
    let rect = Rect::from_min_size(pos2(x, y - galley.size().y / 2.0), galley.size());
    painter.galley(rect.min, galley, color);
    rect
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_elided_at_every_width_with_room_for_its_dots() {
        let ctx = egui::Context::default();
        crate::chrome::install_fonts(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = egui::TextStyle::Body.resolve(ui.style());
            // The width it reports, and where its last glyph ends.
            let widths = |room: f32| {
                lay_out(
                    ui.painter(),
                    &"long ".repeat(40),
                    room,
                    (&font, Color32::WHITE),
                )
                .map(|g| {
                    let last = g.rows[0].glyphs.last().expect("a glyph");
                    (g.size().x, last.pos.x + last.advance_width)
                })
            };
            // In steps of a tenth of a point: a window is any width.
            for tenths in 0..2000_u16 {
                let room = f32::from(tenths) / 10.0;
                match widths(room) {
                    Some((reported, drawn)) => {
                        assert!(reported <= room + 0.5, "{reported} in {room}");
                        assert!(drawn <= room + 1.0, "{drawn} drawn in {room}");
                    }
                    None => assert!(room < 12.0, "nothing in {room}"),
                }
            }
            assert_eq!(widths(5.0), None);
            assert_eq!(widths(-5.0), None);
        });
        out.textures_delta.clear();
    }
}
