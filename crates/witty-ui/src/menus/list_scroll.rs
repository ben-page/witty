//! The scroll a list submenu gets when its rows are taller than the window
//! (#379). One helper, shared by the bar, the context menus and menu mode.
//!
//! egui keeps a drop-down's position inside the window but not its height:
//! a drop-down taller than the window runs off its edge, and the rows past
//! it cannot be reached. So a list (rows the window has, with no fixed
//! count) scrolls inside the window's content height less one row; from a
//! menu bar at the window's bottom, inside the room above the bar less one
//! row. Fixed menus never scroll.

use egui::style::ScrollAnimation;
use egui::{Context, Id, Response, ScrollArea, TextStyle, Ui};

use super::opening::Opening;

/// Draws a submenu's rows with `add_rows`: inside a vertical scroll area
/// no taller than the room above `opening`'s floor when `list`, as they are
/// otherwise. A list shorter than that draws as it would without the scroll
/// area.
pub(super) fn list_rows<R>(
    ui: &mut Ui,
    list: bool,
    opening: Opening,
    add_rows: impl FnOnce(&mut Ui) -> R,
) -> R {
    if !list {
        return add_rows(ui);
    }
    let max = max_list_height(ui, opening);
    // A drop-down's room is its size last frame (at first egui's default
    // area size), and a scroll area is no taller than its room: give it
    // the room it may fill.
    ui.set_max_height(max);
    // The chrome's scroll style (`chrome::scroll_style_to`) keeps the bar
    // beside the rows, not over the shortcuts at their right, and shows it
    // only when they overflow.
    ScrollArea::vertical()
        .max_height(max)
        .show(ui, add_rows)
        .inner
}

/// Brings the highlighted `row`, at `index` of the list `ui` draws, into
/// view once: the list scrolls at once, just enough to show it, until the
/// row has been seen whole. Then the wheel may scroll away from it, until
/// the highlight moves to another row. `depth` is the list's level of the
/// open menu path. Call it inside [`list_rows`]'s `add_rows`, and
/// [`forget_kept`] each frame for the levels not open.
pub(super) fn keep_in_view(ui: &Ui, depth: usize, index: usize, row: &Response) {
    let id = kept_id();
    let seen = ui.data_mut(|d| {
        let levels = d.get_temp_mut_or_default::<Vec<Option<usize>>>(id);
        levels.get(depth).copied().flatten()
    });
    if seen != Some(index) {
        row.scroll_to_me_animation(None, ScrollAnimation::none());
    }
    // Recorded only once the row shows (the first, sizing pass of a
    // drop-down draws nothing), give or take a point of rounding: scrolled
    // to the bottom, the last row ends a fraction past the clip.
    if ui.clip_rect().contains_rect(row.rect.shrink(1.0)) {
        ui.data_mut(|d| {
            let levels = d.get_temp_mut_or_default::<Vec<Option<usize>>>(id);
            if levels.len() <= depth {
                levels.resize(depth + 1, None);
            }
            levels[depth] = Some(index);
        });
    }
}

/// Forgets the rows kept in view at `open` levels and deeper: a level that
/// is closed, or menu mode ended, brings its highlight into view again when
/// it opens.
pub(super) fn forget_kept(ctx: &Context, open: usize) {
    let id = kept_id();
    ctx.data_mut(|d| {
        if let Some(levels) = d
            .get_temp_mut_or_default::<Vec<Option<usize>>>(id)
            .get_mut(open..)
        {
            levels.fill(None);
        }
    });
}

/// Where the rows kept in view are stored, by level.
fn kept_id() -> Id {
    Id::unique("witty-menu-list-kept")
}

/// The distance between consecutive single-line commands.
pub(crate) fn menu_row_height(ui: &Ui) -> f32 {
    let spacing = ui.spacing();
    let button = ui.text_style_height(&TextStyle::Button) + 2.0 * spacing.button_padding.y;
    button.max(spacing.interact_size.y) + spacing.item_spacing.y
}

/// The tallest a list's rows may be: the room between the window's top and
/// `opening`'s floor (the window's bottom, or a bottom bar's top) less one menu
/// row, which leaves room for the drop-down's frame. egui then keeps the
/// whole drop-down inside the window.
fn max_list_height(ui: &Ui, opening: Opening) -> f32 {
    let row = menu_row_height(ui);
    let window = ui.ctx().content_rect();
    (opening.floor(window) - window.min.y - row).max(row)
}
