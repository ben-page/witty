//! The Overview: one list of rows over every workspace, its grouping,
//! filter and search, selection, row actions and what each action does (the
//! model), and the overlay a window draws (a centred panel over the dimmed
//! window, or the whole pane area of a window with no workspace: the
//! toolbar, rows, Clear all, a live preview you can type into, the row
//! menu).
//!
//! The model is pure data in, data out: `OverviewView` is the server's
//! snapshot; [`rows`] flattens it for one window, [`row_actions`] says what
//! a row offers and [`outcome`] what choosing an action does. The overlay's
//! state (`overlay`, `keys`, with its list's rows and selection in
//! `list_state` and its preview, the screen it shows and the keys typed
//! into it, in `preview_state`) is logic tested without a window; `frame`,
//! `toolbar`, `rows` (with `card`, the workspace grouping's cards),
//! `row_menu` and `preview` draw it, from the text `row_text` builds, and
//! return what the pointer did (`feedback`), which the state applies after
//! the draw; the window carries out its effects and shows its dialogs
//! (`dialogs`).

mod actions;
mod card;
pub(crate) mod dialogs;
mod feedback;
pub(crate) mod frame;
mod keys;
mod list_state;
#[cfg(test)]
mod list_state_tests;
mod model;
pub(crate) mod overlay;
#[cfg(test)]
mod overlay_tests;
pub(crate) mod preview;
mod preview_state;
#[cfg(test)]
mod preview_state_tests;
mod row_menu;
mod row_text;
#[cfg(test)]
mod row_text_tests;
mod rows;
#[cfg(test)]
mod tests;
mod toolbar;

#[cfg(test)]
pub use actions::{Outcome, RowAction, outcome, quit_all_text, row_actions};
#[cfg(test)]
pub(crate) use card::CARD_GAP;
#[cfg(test)]
pub(crate) use model::GroupBy;
pub(crate) use model::ListOptions;
pub(crate) use model::terminal_title;
#[cfg(test)]
pub use model::{Collapsed, Keep, Place, Row, StateFilter, rows, select_next};
#[cfg(test)]
pub use overlay::Focus;
#[cfg(test)]
pub use preview_state::visible_rows;
