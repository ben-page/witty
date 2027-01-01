//! The row menu: drawn beside the selected row, returning what the pointer
//! did.

use egui::{Align2, Id, Order, Pos2, Rect, Style, TextWrapMode, vec2};

use super::feedback::MenuFeedback;
use super::overlay::OverviewState;
use super::rows::INDENT;
use crate::uncut::whole_tooltip;

/// Where a menu opens: with its top left corner at `below`, or its bottom left
/// one at `above`.
#[derive(Clone, Copy)]
struct Beside {
    below: Pos2,
    above: Pos2,
}

impl Beside {
    /// Beside its row, drawn at `row`.
    fn row(row: Rect) -> Self {
        let indent = vec2(INDENT, 0.0);
        Self {
            below: row.left_bottom() + indent,
            above: row.left_top() + indent,
        }
    }

    /// At one point.
    fn point(at: Pos2) -> Self {
        Self {
            below: at,
            above: at,
        }
    }

    /// The corner, its place and the most height for a menu that wants
    /// `wanted`: below, or above when it fits only there or has more room
    /// there. With less than [`LEAST_ROOM`] on that side the menu may have as
    /// much as that of the window, and then covers its row.
    fn place(self, wanted: f32, window: Rect) -> (Align2, Pos2, f32) {
        let below = window.bottom() - self.below.y;
        let above = self.above.y - window.top();
        let (corner, at, room) = if wanted > below && above > below {
            (Align2::LEFT_BOTTOM, self.above, above)
        } else {
            (Align2::LEFT_TOP, self.below, below)
        };
        (corner, at, room.max(window.height().min(LEAST_ROOM)))
    }
}

/// The height a long menu has in any window that is as tall.
const LEAST_ROOM: f32 = 400.0;

/// The id of the row menu's area.
pub(crate) fn row_menu_id() -> Id {
    Id::unique("witty-overview-row-menu")
}

/// The row menu, if open: below the selected row or above it, drawn at `selected` (the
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
    let beside = match (m.at(), selected.or(m.row_rect())) {
        (Some(at), _) => Beside::point(at),
        (None, Some(row)) => Beside::row(row),
        (None, None) => Beside::point(window.center()),
    };
    let popup = crate::chrome::menu_styles(ctx, colors).popup;
    let mut style = Style::clone(&ctx.global_style());
    popup.apply(&mut style);
    let margin = egui::Frame::menu(&style).total_margin().sum().y;
    let row = crate::menus::styled_row_height(ctx, &style).ceil();
    let gap = style.spacing.item_spacing.y;
    #[allow(clippy::cast_precision_loss)] // a menu's few entries
    let wanted = m.labels().len() as f32 * row - gap + margin;
    let (corner, at, room) = beside.place(wanted, window);
    let room = (room - margin).max(0.0);
    // Fit whole rows. Tiny windows can still scroll a partial row.
    let rows = ((room + gap) / row).floor().max(1.);
    let height = (rows * row - gap).min(room);
    let mut picked = None;
    // Every row's menu is this one area, which egui would keep at the size and the scroll of the last one: a new menu
    // is sized unseen first, as egui does for a popup.
    let opens = m.fresh() && ctx.current_pass_index() == 0;
    let resp = egui::Area::new(row_menu_id())
        .sizing_pass(opens)
        .order(Order::Foreground)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .pivot(corner)
        .fixed_pos(at)
        .constrain_to(window)
        .show(ctx, |ui| {
            popup.apply(ui.style_mut());
            let frame = egui::Frame::menu(ui.style());
            frame.show(ui, |ui| {
                ui.set_min_width(160.0);
                // The area's own room is a default one as it is sized, then its size last frame.
                ui.set_max_height(height);
                // Keyboard selection should look like a hovered command.
                ui.visuals_mut().selection.bg_fill = colors.menu_hover;
                ui.visuals_mut().selection.stroke = ui.visuals().widgets.hovered.fg_stroke;
                let entries = egui::ScrollArea::vertical()
                    .id_salt("witty-overview-row-menu-entries")
                    .max_height(height)
                    .auto_shrink([true, true])
                    // A held key would outrun an animated scroll to its entry.
                    .animated(false)
                    .min_scrolled_height(0.0);
                // A new menu is on its first entry.
                let shown = crate::menus::opens_at_top(ui, entries).show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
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
                crate::menus::keep_room_for_bar(ui, &shown);
            });
        });
    MenuFeedback {
        picked,
        clicked_elsewhere: !m.fresh() && resp.response.clicked_elsewhere(),
    }
}

#[cfg(test)]
mod tests;
