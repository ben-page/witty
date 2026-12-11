//! The scroll a list submenu gets when its rows are taller than the window
//! (#379). One helper, shared by the bar, the context menus and menu mode.
//!
//! egui keeps a drop-down's position inside the window but not its height:
//! a drop-down taller than the window runs off its edge, and the rows past
//! it cannot be reached. So a list (rows the window has, with no fixed
//! count) scrolls inside the window's content height less one row. Fixed
//! menus never scroll.

use egui::style::ScrollAnimation;
use egui::{Response, ScrollArea, TextStyle, Ui};

/// Draws a submenu's rows with `add_rows`: inside a vertical scroll area
/// no taller than the window when `list`, as they are otherwise. A list
/// shorter than that draws as it would without the scroll area.
pub(super) fn list_rows<R>(ui: &mut Ui, list: bool, add_rows: impl FnOnce(&mut Ui) -> R) -> R {
    if !list {
        return add_rows(ui);
    }
    let max = max_list_height(ui);
    // A drop-down's room is its size last frame (at first egui's default
    // area size), and a scroll area is no taller than its room: give it
    // the room it may fill.
    ui.set_max_height(max);
    ScrollArea::vertical()
        .max_height(max)
        .show(ui, add_rows)
        .inner
}

/// Scrolls the list `row` is in, at once, just enough to show it; nothing
/// when it is in view. Call it inside [`list_rows`]'s `add_rows`.
pub(super) fn keep_in_view(row: &Response) {
    row.scroll_to_me_animation(None, ScrollAnimation::none());
}

/// The tallest a list's rows may be: the window's content height less one
/// menu row, which leaves room for the drop-down's frame. egui then keeps
/// the whole drop-down inside the window.
fn max_list_height(ui: &Ui) -> f32 {
    let spacing = ui.spacing();
    let button = ui.text_style_height(&TextStyle::Button) + 2.0 * spacing.button_padding.y;
    let row = button.max(spacing.interact_size.y) + spacing.item_spacing.y;
    (ui.ctx().content_rect().height() - row).max(row)
}
