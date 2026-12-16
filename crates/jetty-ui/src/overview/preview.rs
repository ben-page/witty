//! Drawing the live preview: its heading, and the part of the previewed
//! terminal's grid that fits (`preview_state::PreviewGrid`, prepared under
//! [`preview_key`]) on a rounded fill.

use egui::{Color32, Rect, Ui};
use jetty_render::{TermCallback, ViewKey};

use super::rows::paint_elided;

/// The renderer key the preview draws under: a key no terminal can have,
/// so the preview's GPU state stays apart from a pane's when the window
/// previews one of its own terminals at another size.
pub(crate) fn preview_key() -> ViewKey {
    ViewKey::OverviewPreview
}

/// Space between the preview's grid and the edge of its fill, in points.
pub(crate) const PREVIEW_PAD: f32 = 10.0;

/// Draws the preview pane: the terminal's title on top, elided with `…` to
/// `title_rect` (and not drawn where the `…` does not fit), then its grid
/// (prepared under [`preview_key`] into `grid`, the snapped grid rect) on a
/// rounded fill in the terminal's background `bg` or, with nothing
/// previewed, a hint. The fill is outlined in 1 point: the keyboard's
/// colour while `has_keyboard`, else `edge` (the chrome's `preview_edge`).
pub(super) fn draw(
    ui: &Ui,
    title_rect: Rect,
    grid: Option<Rect>,
    title: &str,
    has_keyboard: bool,
    (bg, edge): (Color32, Color32),
) {
    let painter = ui.painter();
    let visuals = ui.visuals();
    let font = egui::TextStyle::Body.resolve(ui.style());
    paint_elided(
        painter,
        title,
        title_rect.left(),
        title_rect.right(),
        title_rect.center().y,
        (&font, visuals.strong_text_color()),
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
    let outline = if has_keyboard {
        visuals.selection.bg_fill
    } else {
        edge
    };
    painter.rect_stroke(
        pane,
        radius,
        egui::Stroke::new(crate::chrome::EDGE_W, outline),
        egui::StrokeKind::Inside,
    );
}
