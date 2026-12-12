//! The row menu: drawn beside the selected row, returning what the pointer
//! did.

use egui::{Id, Order, Rect, vec2};

use super::feedback::MenuFeedback;
use super::overlay::OverviewState;
use super::rows::INDENT;

/// The row menu, if open: beside the selected row, drawn at `selected` (the
/// rect the list drew it at this frame; the list scrolls it into view when
/// the menu opens) or where it was right-clicked. A menu whose row is not
/// drawn this frame is not drawn. It is never taller than the window: its
/// entries scroll, and the one the keyboard is on is kept in view. Returns
/// what the pointer did: a click on an entry, or one elsewhere after its
/// first frame.
pub(super) fn menu(ctx: &egui::Context, s: &OverviewState, selected: Option<Rect>) -> MenuFeedback {
    let Some(m) = s.menu() else {
        return MenuFeedback::default();
    };
    let Some(at) = m
        .at()
        .or_else(|| selected.map(|r| r.left_bottom() + vec2(INDENT, 0.0)))
    else {
        return MenuFeedback::default();
    };
    let window = ctx.content_rect();
    let mut picked = None;
    let resp = egui::Area::new(Id::unique("jetty-overview-row-menu"))
        .order(Order::Foreground)
        .fixed_pos(at)
        .constrain_to(window)
        .show(ctx, |ui| {
            let frame = egui::Frame::menu(ui.style());
            let room = (window.height() - frame.total_margin().sum().y).max(0.0);
            frame.show(ui, |ui| {
                ui.set_min_width(160.0);
                egui::ScrollArea::vertical()
                    .id_salt("jetty-overview-row-menu-entries")
                    .max_height(room)
                    .auto_shrink([true, true])
                    .show(ui, |ui| {
                        for (i, label) in m.labels().iter().enumerate() {
                            let resp = ui.selectable_label(i == m.highlight(), label.as_str());
                            if resp.clicked() {
                                picked = Some(i);
                            }
                            if m.follow() && i == m.highlight() {
                                resp.scroll_to_me(None);
                            }
                        }
                    });
            });
        });
    MenuFeedback {
        picked,
        clicked_elsewhere: !m.fresh() && resp.response.clicked_elsewhere(),
    }
}
