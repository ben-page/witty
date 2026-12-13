//! Drawing the live preview: its heading, and the part of the previewed
//! terminal's grid that fits (`preview_state::PreviewGrid`, prepared under
//! [`preview_key`]) on a rounded fill.

use egui::{Color32, Rect, Ui};
use jetty_render::{TermCallback, ViewKey};

/// The renderer key the preview draws under: a key no terminal can have,
/// so the preview's GPU state stays apart from a pane's when the window
/// previews one of its own terminals at another size.
pub(crate) fn preview_key() -> ViewKey {
    ViewKey::OverviewPreview
}

/// Space between the preview's grid and the edge of its fill, in points.
pub(crate) const PREVIEW_PAD: f32 = 10.0;

/// Draws the preview pane: the terminal's title on top, then its grid
/// (prepared under [`preview_key`] into `grid`, the snapped grid rect) on a
/// rounded fill or, with nothing previewed, a hint. `has_keyboard` draws the
/// keyboard's outline; without it the fill alone sets it apart.
pub(super) fn draw(
    ui: &Ui,
    title_rect: Rect,
    grid: Option<Rect>,
    title: &str,
    has_keyboard: bool,
    bg: Color32,
) {
    let painter = ui.painter();
    let visuals = ui.visuals();
    let font = egui::TextStyle::Body.resolve(ui.style());
    painter.text(
        title_rect.left_center(),
        egui::Align2::LEFT_CENTER,
        title,
        font,
        visuals.strong_text_color(),
    );
    let Some(rect) = grid else {
        return;
    };
    let pane = rect.expand(PREVIEW_PAD);
    let radius = egui::CornerRadius::same(8);
    painter.rect_filled(pane, radius, bg);
    painter.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        TermCallback { key: preview_key() },
    ));
    if has_keyboard {
        painter.rect_stroke(
            pane,
            radius,
            egui::Stroke::new(1.0, visuals.selection.bg_fill),
            egui::StrokeKind::Inside,
        );
    }
}
