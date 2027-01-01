//! The menu bar and the right-click menus of tabs, panes and the scratch
//! terminal (spec §6.3). Menus only report the [`Command`](crate::command::Command) the user picked;
//! the app carries it out.
//!
//! The bar's menus are arranged by noun: File, Edit, Pane, Tab,
//! Workspace, Help. Each is built as [`Entry`](tree::Entry) data by [`menu_entries`], with
//! chord letters from [`tree`], and drawn from that data, each title and
//! entry after its letter's badge. Menu mode ([`mode`]) draws the same
//! entries with their letters lit.
//!
//! The modules: `bar` draws the menu bar and its drop-downs, `context` the
//! right-click menus, `hints` decides each letter's badge and when holding a
//! chord modifier lights them, `badge` draws the badges, `layout` lists each
//! bar menu's entries, `mode_view` draws menu mode, `overview_button` is the
//! button at the bar's right end, `pill` the Witty mode and activity pills to its left,
//! `opening` decides where the bar's drop-downs and submenus open (downward,
//! or upward from a bottom bar) and whether a popup need be built at all,
//! `submenu` draws a bottom bar's submenus opened with the mouse, and
//! `list_scroll` is the scroll a tall list submenu gets.
//! `scroll_tests` tests that scroll, `list_opening_tests` how such a list
//! opens, and `placement_tests` where a bottom bar's drop-downs open.

mod badge;
mod bar;
mod context;
pub mod hints;
mod layout;
mod list_scroll;
pub mod mode;
mod mode_view;
mod opening;
mod overview_button;
mod pill;
mod submenu;
pub mod tree;

#[cfg(test)]
pub use bar::menu_entries;
pub use bar::{MenuPick, menu_bar, menu_popup_id, path_entries};
pub(crate) use context::show_context_menu;
pub use context::{pane_menu, scratch_menu, tab_menu};
pub(crate) use list_scroll::{
    keep_room_for_bar, menu_row_height, opens_at_row, opens_at_top, styled_row_height,
};
pub use overview_button::OverviewButton;
#[cfg(test)]
pub use overview_button::badge_text;

pub(crate) use bar::{closed_label, session_label};
pub(crate) use layout::placed_commands;
pub(crate) use mode_view::keycap_format;
pub(crate) use opening::{any_open, opens_upward, popup_wanted};

#[cfg(test)]
mod list_opening_tests;
#[cfg(test)]
mod placement_tests;
#[cfg(test)]
mod scroll_tests;
#[cfg(test)]
mod tests;
