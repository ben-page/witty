//! The row menu: drawn beside the selected row, returning what the pointer
//! did.

use egui::{Id, Order, Pos2, Rect, vec2};

use super::feedback::MenuFeedback;
use super::overlay::OverviewState;
use super::rows::INDENT;
use crate::uncut::whole_tooltip;

/// Where the menu opens beside its row, drawn at `row`.
fn beside(row: Rect) -> Pos2 {
    row.left_bottom() + vec2(INDENT, 0.0)
}

/// The id of the row menu's area.
pub(crate) fn row_menu_id() -> Id {
    Id::unique("witty-overview-row-menu")
}

/// The row menu, if open: beside the selected row, drawn at `selected` (the
/// rect the list drew it at this frame; the list scrolls it into view when
/// the menu opens), else where it was last drawn, or where it was
/// right-clicked; at the window's centre when its row was never drawn.
/// It is never taller than the window: its
/// entries scroll, and the one the keyboard is on is kept in view. Returns
/// what the pointer did: a click on an entry, or one elsewhere after its
/// first frame.
pub(super) fn menu(
    ctx: &egui::Context,
    s: &OverviewState,
    selected: Option<Rect>,
    colors: &crate::chrome::ChromeColors,
) -> MenuFeedback {
    let Some(m) = s.menu() else {
        return MenuFeedback::default();
    };
    let window = ctx.content_rect();
    // This frame's rect of the row if drawn, else where it was last drawn;
    // a menu that was never beside its row (not drawn when it opened) is
    // at the window's centre, so a menu that takes keys is always drawn.
    let at = m.at().unwrap_or_else(|| {
        selected
            .or(m.row_rect())
            .map_or_else(|| window.center(), beside)
    });
    let mut picked = None;
    // Every row's menu is this one area, which egui would keep at the size and the scroll of the last one: a new menu
    // is sized unseen first, as egui does for a popup.
    let opens = m.fresh() && ctx.current_pass_index() == 0;
    let resp = egui::Area::new(row_menu_id())
        .sizing_pass(opens)
        .order(Order::Foreground)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .fixed_pos(at)
        .constrain_to(window)
        .show(ctx, |ui| {
            crate::chrome::menu_styles(ctx, colors)
                .popup
                .apply(ui.style_mut());
            let frame = egui::Frame::menu(ui.style());
            let room = (window.height() - frame.total_margin().sum().y).max(0.0);
            // Fit whole rows when the menu opens. Tiny windows can still scroll a partial row.
            let row = crate::menus::menu_row_height(ui).ceil();
            let gap = ui.spacing().item_spacing.y;
            let rows = ((room + gap) / row).floor().max(1.);
            let height = (rows * row - gap).min(room);
            frame.show(ui, |ui| {
                ui.set_min_width(160.0);
                // Keyboard selection should look like a hovered command.
                ui.visuals_mut().selection.bg_fill = colors.menu_hover;
                ui.visuals_mut().selection.stroke = ui.visuals().widgets.hovered.fg_stroke;
                let entries = egui::ScrollArea::vertical()
                    .id_salt("witty-overview-row-menu-entries")
                    .max_height(height)
                    .auto_shrink([true, true])
                    .min_scrolled_height(0.0);
                // A new menu is on its first entry.
                crate::menus::opens_at_top(ui, entries).show(ui, |ui| {
                    for (i, label) in m.labels().iter().enumerate() {
                        let resp = ui.selectable_label(i == m.highlight(), label.as_str());
                        if resp.clicked() {
                            picked = Some(i);
                        }
                        if let Some(whole) = m.whole_label(i) {
                            whole_tooltip(&resp, whole, || Some(whole.into()));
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

#[cfg(test)]
mod tests;
