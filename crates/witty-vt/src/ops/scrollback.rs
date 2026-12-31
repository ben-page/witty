//! Clearing the display into history, and clearing history.

use crate::ops::Ctx;
use crate::state::Screen;

/// Clears the display, pushing its text into history (`ED 2`). The cursor stays where it is.
pub(crate) fn erase_display(ctx: &mut Ctx<'_>) {
    super::graphics::erase(ctx, |_, _| ((0, 0), (u16::MAX, u16::MAX)));
    clear(ctx.screen());
    super::marks::display_cleared(ctx.state);
}

/// Clears history (`ED 3`) and returns the viewport to the live screen.
pub(crate) fn erase_scrollback(ctx: &mut Ctx<'_>) {
    ctx.screen().grid.clear_history();
    ctx.state.graphics.collect(&ctx.state.screens);
    ctx.state.viewport.scroll_to_bottom();
}

/// Pushes `screen`'s text into its history and blanks it in the erase style, as xterm's `ClearScreen` does: the
/// cursor does not move, but a pending wrap is forgotten. A screen without history drops its rows.
pub(crate) fn clear(screen: &mut Screen) {
    let blank = screen.blank();
    screen.grid.push_screen(blank);
    screen.cursor.clear_pending_wrap();
}
