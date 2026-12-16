//! The Settings dialog's model: the draft of edits over the loaded settings,
//! and the catalogue search. Pure; the egui view lives beside them.
//!
//! The modules: `draft` holds the draft of edits, `profiles` the profile list's
//! draft, `profile_fields` a profile's typed fields, `search` the catalogue
//! search, `field_text` the text fields, `list_op` the list moves,
//! `open_config` the launch behind the "Open config.toml" button, `shortcuts`
//! the Shortcuts page's groups, shortcut draft and clash questions, `locked`
//! which file error makes those pages read-only, `recorder` the reading of a
//! key press as a chord, and `snapshot` what those pages read from the draft,
//! built once per change.

pub(crate) mod draft;
pub(crate) mod field_text;
pub(crate) mod list_op;
pub(crate) mod locked;
pub(crate) mod open_config;
pub(crate) mod profile_fields;
pub(crate) mod profiles;
pub(crate) mod recorder;
pub(crate) mod search;
pub(crate) mod shortcuts;
pub(crate) mod snapshot;
