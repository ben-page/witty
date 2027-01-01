//! The scroll a list submenu gets when its rows are taller than the window
//! (#379). One helper, shared by the bar, the context menus and menu mode.
//!
//! egui keeps a drop-down's position inside the window but not its height:
//! a drop-down taller than the window runs off its edge, and the rows past
//! it cannot be reached. So a list (rows the window has, with no fixed
//! count) scrolls inside the window's content height less one row; from a
//! menu bar at the window's bottom, inside the room above the bar less one
//! row. Fixed menus never scroll.
//!
//! Each time a list opens it starts afresh: at its top, or with the row it
//! opens at in view ([`list_rows`]), with room for its scroll bar from the
//! first frame, so no row moves after it. A row is one line: a name wider
//! than its room ends in an ellipsis.

use egui::containers::scroll_area::{ScrollAreaOutput, State};
use egui::{
    Context, Id, IdSalt, Rangef, Rect, Response, ScrollArea, Style, TextStyle, TextWrapMode, Ui,
};

use super::opening::Opening;

/// The row a list has in view when it opens: the highlighted one, or with
/// none the current tab's or this workspace's.
#[derive(Clone, Copy)]
pub(super) struct StartRow {
    /// Where the row was drawn.
    pub rect: Rect,
    /// The list, already open, scrolls to it too ([`to_bring_in_view`]).
    pub follow: bool,
}

/// Draws a submenu's rows with `add_rows`: inside a vertical scroll area
/// no taller than the room above `opening`'s floor when `list`, as they are
/// otherwise. A list shorter than that draws as it would without the scroll
/// area. `add_rows` may leave the row the list opens at: it is in view when
/// the list opens, and after that scrolls as any other unless it says to
/// follow it.
pub(super) fn list_rows<R>(
    ui: &mut Ui,
    list: bool,
    opening: Opening,
    add_rows: impl FnOnce(&mut Ui, &mut Option<StartRow>) -> R,
) -> R {
    let mut start = None;
    if !list {
        return add_rows(ui, &mut start);
    }
    let max = max_list_height(ui, opening);
    // A drop-down's room is its size last frame (at first egui's default
    // area size), and a scroll area is no taller than its room: give it
    // the room it may fill.
    ui.set_max_height(max);
    // The chrome's scroll style (`chrome::scroll_style_to`) keeps the bar
    // beside the rows, not over the shortcuts at their right, and shows it
    // only when they overflow.
    let salt = "witty-menu-list";
    let mut area = ScrollArea::vertical().id_salt(salt).max_height(max);
    // The scroll area's own id, which it makes of the salt's hash.
    let id = ui.make_persistent_id(IdSalt::new(salt));
    let next = id.with("witty-menu-list-next");
    // egui draws a drop-down's first pass unseen, to size it.
    let opens = ui.is_sizing_pass();
    if opens {
        State::default().store(ui.ctx(), id);
    } else if let Some(y) = ui.data_mut(|d| d.remove_temp::<f32>(next)) {
        area = area.vertical_scroll_offset(y);
    }
    let mut top = 0.0;
    let shown = area.show(ui, |ui| {
        ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
        top = ui.max_rect().top();
        add_rows(ui, &mut start)
    });
    debug_assert_eq!(id, shown.id, "the list's scroll area");
    let (view, rows) = (shown.inner_rect, shown.content_size);
    keep_room_for_bar(ui, &shown);
    let y = start.and_then(|row| {
        let place = Rangef::new(row.rect.top() - top, row.rect.bottom() - top);
        let at = (place, view.height(), rows.y);
        if opens {
            Some(first_offset(at))
        } else {
            let gap = ui.spacing().item_spacing.y;
            row.follow
                .then(|| nearest_offset(at, view.top() - top, gap))
        }
    });
    if opens || y.is_some() {
        // For the next pass: this one is laid out.
        ui.data_mut(|d| d.insert_temp(next, y.unwrap_or_default()));
        ui.request_repaint();
    }
    shown.inner
}

/// `area`, `view` tall, for a drop-down list of rows [`menu_row_height`]
/// apart that another widget than a menu opens: as it opens, row `index` is
/// in view, wherever the list was scrolled to when it closed.
pub(crate) fn opens_at_row(ui: &Ui, area: ScrollArea, view: f32, index: usize) -> ScrollArea {
    if !ui.is_sizing_pass() {
        return area;
    }
    let row = menu_row_height(ui);
    #[allow(clippy::cast_precision_loss)] // a list's few rows
    let top = index as f32 * row;
    // The scroll area itself stops at the end of its rows.
    let place = (Rangef::new(top, top + row), view, f32::INFINITY);
    area.vertical_scroll_offset(first_offset(place))
}

/// As a popup is sized, makes `ui` as wide as the rows its scroll area `shown`
/// drew and, when they are too tall for it, the bar the next pass draws
/// beside them: a narrower one would cut or wrap its rows then.
pub(crate) fn keep_room_for_bar<R>(ui: &mut Ui, shown: &ScrollAreaOutput<R>) {
    if !ui.is_sizing_pass() {
        return;
    }
    let (view, rows) = (shown.inner_rect, shown.content_size);
    let mut width = rows.x;
    if view.height().ceil() < rows.y {
        width += ui.spacing().scroll.allocated_width();
    }
    ui.set_min_width(width);
}

/// `area` for what fills a popup: as it opens, it is at its top, wherever it
/// was scrolled to when it closed. egui keeps a closed popup's scroll, and
/// draws a popup's first pass unseen, to size it.
pub(crate) fn opens_at_top(ui: &Ui, area: ScrollArea) -> ScrollArea {
    if ui.is_sizing_pass() {
        area.vertical_scroll_offset(0.0)
    } else {
        area
    }
}

/// A row's place among its list's rows, the height of the view, and the
/// height of all the rows.
type Place = (Rangef, f32, f32);

/// How far a list opens scrolled for a row: not at all when its top shows
/// the row, else with the row in the middle, as far as the list goes.
fn first_offset((row, view, rows): Place) -> f32 {
    if row.max <= view {
        0.0
    } else {
        (row.center() - view / 2.0).clamp(0.0, (rows - view).max(0.0))
    }
}

/// The offset nearest to `now` that shows a row, and `gap` beyond it.
fn nearest_offset((row, view, rows): Place, now: f32, gap: f32) -> f32 {
    let (first, last) = (row.max + gap - view, row.min - gap);
    now.max(first).min(last).clamp(0.0, (rows - view).max(0.0))
}

/// Whether the highlighted `row`, at `index` of the list `ui` draws, is yet
/// to be brought into view: once, until the row has been seen whole. Then the
/// wheel may scroll away from it, until the highlight moves to another row.
/// `depth` is the list's level of the open menu path. Call it inside
/// [`list_rows`]'s `add_rows`, and [`forget_kept`] each frame for the levels
/// not open.
pub(super) fn to_bring_in_view(ui: &Ui, depth: usize, index: usize, row: &Response) -> bool {
    if ui.is_sizing_pass() {
        // Nothing is seen in it, and the list opens at the row anyway.
        return false;
    }
    let id = kept_id();
    let seen = ui.data_mut(|d| {
        let levels = d.get_temp_mut_or_default::<Vec<Option<usize>>>(id);
        levels.get(depth).copied().flatten()
    });
    if seen == Some(index) {
        return false;
    }
    // Give or take a point of rounding: scrolled to the bottom, the last row
    // ends a fraction past the clip.
    let whole = ui.clip_rect().contains_rect(row.rect.shrink(1.0));
    if whole {
        ui.data_mut(|d| {
            let levels = d.get_temp_mut_or_default::<Vec<Option<usize>>>(id);
            if levels.len() <= depth {
                levels.resize(depth + 1, None);
            }
            levels[depth] = Some(index);
        });
    }
    !whole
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
    styled_row_height(ui.ctx(), ui.style())
}

/// [`menu_row_height`] in a menu of `style`, before there is a [`Ui`] for it.
pub(crate) fn styled_row_height(ctx: &Context, style: &Style) -> f32 {
    let spacing = &style.spacing;
    let text = ctx.fonts_mut(|f| f.row_height(&TextStyle::Button.resolve(style)));
    let button = text + 2.0 * spacing.button_padding.y;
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
