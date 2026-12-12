//! The row menu: drawn beside the selected row, returning what the pointer
//! did.

use egui::{Id, Order, Rect, vec2};

use super::feedback::MenuFeedback;
use super::overlay::OverviewState;
use super::rows::INDENT;

/// The row menu, if open: beside the selected row, drawn at `selected`
/// (or where it was right-clicked). Returns what the pointer did: a click
/// on an entry, or one elsewhere after its first frame.
pub(super) fn menu(ctx: &egui::Context, s: &OverviewState, selected: Option<Rect>) -> MenuFeedback {
    let Some(m) = s.menu() else {
        return MenuFeedback::default();
    };
    let at = m
        .at()
        .or_else(|| selected.map(|r| r.left_bottom() + vec2(INDENT, 0.0)))
        .unwrap_or_else(|| ctx.content_rect().center());
    let mut picked = None;
    let resp = egui::Area::new(Id::unique("jetty-overview-row-menu"))
        .order(Order::Foreground)
        .fixed_pos(at)
        .show(ctx, |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                ui.set_min_width(160.0);
                for (i, label) in m.labels().iter().enumerate() {
                    if ui
                        .selectable_label(i == m.highlight(), label.as_str())
                        .clicked()
                    {
                        picked = Some(i);
                    }
                }
            });
        });
    MenuFeedback {
        picked,
        clicked_elsewhere: !m.fresh() && resp.response.clicked_elsewhere(),
    }
}
