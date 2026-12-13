//! The Settings dialog's model: the draft of edits over the loaded settings,
//! and the catalogue search. Pure; the egui view lives beside them.
//!
//! The modules: `draft` holds the draft of edits, `search` the catalogue
//! search, `field_text` the text fields, `list_op` the list moves, and
//! `open_config` the launch behind the "Open config.toml" button.

pub(crate) mod draft;
pub(crate) mod field_text;
pub(crate) mod list_op;
pub(crate) mod open_config;
pub(crate) mod search;
