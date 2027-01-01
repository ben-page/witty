//! The Overview: one list of rows over every workspace, its grouping, filter
//! and search, selection, row actions and what each action does (the model),
//! and the overlay a window draws (a centred sheet over the dimmed window, or
//! the whole pane area of a window with no workspace: the toolbar, rows,
//! Clear all, a live preview you can type into, the row menu).
//!
//! The model is pure data in, data out: `OverviewView` is the server's
//! snapshot; [`rows`] (in `model`, with its children `status` and
//! `workspace`) flattens it for one window into the rows `row_types` defines,
//! [`row_actions`] (in `actions`, with its child `quit_all`, the Quit and End
//! Everything list's text) says what a row offers and [`outcome`] what
//! choosing an action does. The overlay's state is logic tested without a
//! window: `overlay` (`OverviewState`: the parts below, the keyboard
//! position, the effects and the dialog for the window) with `overlay_types`
//! (its plain types: `KeyboardAt`, `ToolbarItem`, `Effect`) and its children
//! `listing`, `menu` and `previewed`, `keys` (its keys), `list_state` (the
//! list's rows and selection, with its children `clicks`, the click sequence
//! on the rows, `metrics`, heights and paging, and `options`, its filter,
//! grouping and folds), `preview_state` (the preview, the screen it shows and
//! the keys typed into it, with its child `grid`, the part of the screen that
//! fits), `menu_state` (the row menu) and `paste_pin` (where a requested
//! paste goes, while it may arrive). `toolbar_layout` places the toolbar's
//! controls for the width it has. `frame`, `toolbar`, `rows` (with its
//! child `paint`, one row's painting, and `card`, the workspace grouping's
//! cards), `row_menu` and `preview` draw it, from the text `row_text` builds
//! (`elided` cuts each to its room) and with the names `row_name` gives a
//! screen reader, and return what the pointer did
//! (`feedback`), which the state applies after the draw; the window carries
//! out its effects and shows its dialogs (`dialogs`). The tests: `tests` (the
//! model, and the fixtures the others share; its child `repo` holds the repo
//! line's tests, `offers` those of a row's offers and steps), `overlay_tests`
//! (the whole overlay), `list_state_tests`, `preview_state_tests`,
//! `row_text_tests`, `cut_notice_tests` (the line that says the server cut the
//! list) and `crash_notice_tests` (the row that says crash protection is off).

mod actions;
mod card;
#[cfg(test)]
mod crash_notice_tests;
#[cfg(test)]
mod cut_notice_tests;
pub(crate) mod dialogs;
use crate::line_text as elided;
mod feedback;
pub(crate) mod frame;
mod keys;
mod list_state;
#[cfg(test)]
mod list_state_tests;
mod menu_state;
mod model;
pub(crate) mod overlay;
#[cfg(test)]
mod overlay_tests;
mod overlay_types;
mod paste_pin;
pub(crate) mod preview;
mod preview_state;
#[cfg(test)]
mod preview_state_tests;
mod row_menu;
mod row_name;
mod row_text;
#[cfg(test)]
mod row_text_tests;
mod row_types;
mod rows;
#[cfg(test)]
mod tests;
pub(crate) mod toolbar;
pub(crate) mod toolbar_layout;

#[cfg(test)]
pub use actions::{Outcome, RowAction, outcome, quit_all_text, row_actions};
#[cfg(test)]
pub(crate) use card::CARD_GAP;
pub(crate) use feedback::OverviewFacts;
pub(crate) use keys::OVERVIEW_KEPT;
pub(crate) use model::{SCRATCH_TITLE, terminal_title};
#[cfg(test)]
pub use model::{rows, select_next};
#[cfg(test)]
pub use overlay::KeyboardAt;
#[cfg(test)]
pub(crate) use preview_state::{RESIZE_DWELL, SEEN_DWELL};
#[cfg(test)]
pub use preview_state::{visible_cols, visible_rows};
pub(crate) use row_menu::row_menu_id;
pub(crate) use row_types::GroupBy;
pub(crate) use row_types::ListOptions;
#[cfg(test)]
pub use row_types::{Collapsed, Keep, Place, Row, StateFilter};
