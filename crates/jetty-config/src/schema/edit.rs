//! The pure edit of the config file's text: the edits the client makes, and
//! [`edit_text`], which applies them keeping everything else byte for byte.

use std::path::Path;

use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

use crate::ConfigError;
use crate::schema::settings::{Settings, line_col, parse};

/// A value the config file holds: a scalar, or a list of strings.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum SettingValue {
    /// A boolean.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A float, written in the shortest decimal form that round-trips.
    Float(f64),
    /// A string.
    Str(String),
    /// A list of strings, written as a one-line array.
    List(Vec<String>),
}

impl SettingValue {
    /// An `f32` setting as a [`SettingValue::Float`], through the `f32`'s
    /// shortest decimal, so 14.1f32 is 14.1, not 14.100000381.
    pub(crate) fn from_f32(v: f32) -> Self {
        Self::Float(
            v.to_string()
                .parse::<f64>()
                .unwrap_or_else(|_| f64::from(v)),
        )
    }

    fn to_toml(&self) -> Value {
        match self {
            Self::Bool(b) => Value::from(*b),
            Self::Int(i) => Value::from(*i),
            Self::Float(f) => Value::from(*f),
            Self::Str(s) => Value::from(s.as_str()),
            Self::List(items) => Value::Array(items.iter().map(String::as_str).collect()),
        }
    }
}

/// One edit to the config file: set a key, or remove it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct SettingEdit {
    /// A dotted path: `"scrollback_lines"` (top level), `"font.size_px"`
    /// (a table's key) or, with `profile`, `"profiles.shortcut"`.
    pub key: &'static str,
    /// The new value; `None` removes the key.
    pub value: Option<SettingValue>,
    /// The `[[profiles]]` table the edit is in, by its `name`; `None` for any
    /// other edit. Set by [`SettingEdit::in_profile`].
    pub profile: Option<String>,
}

impl SettingEdit {
    /// An edit of `key` (`"profiles.shortcut"`) in the `[[profiles]]` table
    /// whose `name` is `profile`: `value` sets it, `None` removes it.
    #[must_use]
    pub fn in_profile(profile: &str, key: &'static str, value: Option<SettingValue>) -> Self {
        Self {
            key,
            value,
            profile: Some(profile.to_owned()),
        }
    }
}

/// Applies `edits` to the config file's `text` and returns the new text,
/// keeping everything an edit does not touch byte for byte (comments, layout
/// and the text of any key that has an error). `path` is used only in error
/// text. It does no file system call.
///
/// An error in a top-level key the edits do not touch does not block it,
/// unless the edits caused it: a key that had no error and has one after the
/// edits (a profile whose shortcut an edit to `[keys]` takes) refuses them. A
/// top-level key is the first segment of an edit's key (`font` for
/// `font.size_px`). A top-level array (`shell`) is one setting, even with a
/// wrong item in it; a table, inline table or array of tables is not.
///
/// # Errors
/// [`ConfigError::Parse`] if `text` is not TOML, [`ConfigError::Edit`] if an
/// edit cannot be applied, and the first error (in file order, with its place
/// in the new text) of a top-level key that, after the edits, has an error and
/// was touched by an edit or had no error before.
pub fn edit_text(path: &Path, text: &str, edits: &[SettingEdit]) -> Result<String, ConfigError> {
    let mut doc: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        let (line, col) = e.span().map_or((1, 1), |s| line_col(text, s.start));
        ConfigError::Parse {
            path: path.to_owned(),
            line,
            col,
            key: None,
            message: e.message().to_owned(),
        }
    })?;
    for edit in edits {
        apply(&mut doc, edit).map_err(|message| ConfigError::Edit {
            path: path.to_owned(),
            message,
        })?;
    }
    let out = doc.to_string();
    let touched: Vec<&str> = edits
        .iter()
        .filter_map(|e| e.key.split('.').next())
        .collect();
    // A key paired with another (`[keys]` and `[[profiles]]`, `[[profiles]]`
    // and `default_profile`) can break through an edit that does not touch
    // it: an error at a key that had none before is the edit's too.
    let before = parse(path, text, &Settings::default()).errors;
    let had_error = |k: &str| before.iter().any(|e| e.key() == Some(k));
    match parse(path, &out, &Settings::default())
        .errors
        .into_iter()
        .find(|e| {
            e.key()
                .is_some_and(|k| touched.contains(&k) || !had_error(k))
        }) {
        Some(e) => Err(e),
        None => Ok(out),
    }
}

/// Sets or removes the edit's key, keeping a replaced value's decor (its
/// spacing and trailing comment) and the table's form (header, inline,
/// dotted). A missing table becomes a `[table]` header; removing from a
/// missing table or removing a missing key is a no-op. A one-segment key
/// whose value is a table, an inline table or an array holding an inline
/// table is refused; any other array (empty included) is one setting,
/// replaced whole (comments inside its brackets are lost). So `shell = ["zsh",
/// 1]`, a loader error, can still be repaired. A profile's edit
/// ([`SettingEdit::in_profile`]) goes to its profile's table
/// ([`profile_table`]); a missing profile is refused.
fn apply(doc: &mut DocumentMut, edit: &SettingEdit) -> Result<(), String> {
    let mut parts = edit.key.split('.');
    let (table, key) = match (parts.next(), parts.next(), parts.next()) {
        (Some(key), None, _) if !key.is_empty() => (None, key),
        (Some(table), Some(key), None) if !table.is_empty() && !key.is_empty() => {
            (Some(table), key)
        }
        _ => return Err(format!("{:?} is not a setting key", edit.key)),
    };
    if let Some(profile) = &edit.profile {
        if table != Some(PROFILES) {
            return Err(format!("{:?} is not a profile's key", edit.key));
        }
        let (tl, inline) =
            profile_table(doc, profile).ok_or_else(|| format!("no profile named {profile:?}"))?;
        match &edit.value {
            Some(value) => set_in(tl, inline, key, value),
            None => remove_in(tl, inline, key),
        }
        return Ok(());
    }
    // A table in any form (header, inline, array of tables) is not one
    // setting: setting or removing it would replace them all. Any other array
    // is one setting, even one holding a wrong item.
    if table.is_none()
        && doc.get(key).is_some_and(|item| match item.as_value() {
            None => true,
            Some(Value::Array(a)) => a.iter().any(Value::is_inline_table),
            Some(v) => v.is_inline_table(),
        })
    {
        return Err(format!(
            "{key} is a table or a list of tables, not a setting"
        ));
    }
    let Some(value) = &edit.value else {
        match table {
            None => {
                doc.remove(key);
            }
            Some(table) => {
                if let Some(item) = doc.get_mut(table) {
                    let inline = item.is_inline_table();
                    let tl = item
                        .as_table_like_mut()
                        .ok_or_else(|| format!("{table} is not a table"))?;
                    remove_in(tl, inline, key);
                }
            }
        }
        return Ok(());
    };
    let inline = table.is_some_and(|t| doc.get(t).is_some_and(Item::is_inline_table));
    let tl: &mut dyn TableLike = match table {
        None => doc.as_table_mut(),
        Some(table) => {
            if doc.get(table).is_none() {
                doc.insert(table, Item::Table(Table::new()));
            }
            doc.get_mut(table)
                .and_then(Item::as_table_like_mut)
                .ok_or_else(|| format!("{table} is not a table"))?
        }
    };
    set_in(tl, inline, key, value);
    Ok(())
}

/// The top-level key of the profiles, and the first segment of a profile's
/// edit's key.
const PROFILES: &str = "profiles";

/// The table of the profile named `name`, and whether it is an inline table:
/// the first `[[profiles]]` table, or inline table in `profiles = [{ … }]`,
/// whose `name` is `name`. `None` when there is none.
fn profile_table<'a>(
    doc: &'a mut DocumentMut,
    name: &str,
) -> Option<(&'a mut dyn TableLike, bool)> {
    match doc.get_mut(PROFILES)? {
        Item::ArrayOfTables(tables) => tables
            .iter_mut()
            .find(|t| t.get("name").and_then(Item::as_str) == Some(name))
            .map(|t| (t as &mut dyn TableLike, false)),
        Item::Value(Value::Array(values)) => values
            .iter_mut()
            .filter_map(Value::as_inline_table_mut)
            .find(|t| t.get("name").and_then(Value::as_str) == Some(name))
            .map(|t| (t as &mut dyn TableLike, true)),
        _ => None,
    }
}

/// Sets `key` in `tl` to `value`. A replaced value keeps its decor; a new key
/// goes last, and in an `inline` table it takes the old last value's suffix
/// (the space before `}`), so the comma follows that value directly.
fn set_in(tl: &mut dyn TableLike, inline: bool, key: &str, value: &SettingValue) {
    let mut new = value.to_toml();
    if let Some(item) = tl.get_mut(key) {
        if let Some(old) = item.as_value() {
            *new.decor_mut() = old.decor().clone();
        }
        *item = Item::Value(new);
        return;
    }
    if let Some(old) = tl
        .iter_mut()
        .last()
        .and_then(|(_, i)| i.as_value_mut())
        .filter(|_| inline)
    {
        let suffix = old.decor().suffix().cloned();
        old.decor_mut().set_suffix("");
        if let Some(suffix) = suffix {
            new.decor_mut().set_suffix(suffix);
        }
    }
    tl.insert(key, Item::Value(new));
}

/// Removes `key` from `tl`, if it is there. In an `inline` table the removed
/// last value carried the space before `}`; the new last value takes it.
fn remove_in(tl: &mut dyn TableLike, inline: bool, key: &str) {
    let was_last = tl.iter().last().is_some_and(|(k, _)| k == key);
    let removed = tl.remove(key);
    if inline && was_last {
        let suffix = removed
            .as_ref()
            .and_then(Item::as_value)
            .and_then(|v| v.decor().suffix().cloned());
        if let (Some(suffix), Some(last)) = (
            suffix,
            tl.iter_mut().last().and_then(|(_, i)| i.as_value_mut()),
        ) {
            last.decor_mut().set_suffix(suffix);
        }
    }
}

/// The tests' commented config: a comment line, then a top-level key and a
/// table's key, each with a trailing comment. Shared by the writer's and the
/// catalogue's tests.
#[cfg(test)]
pub(crate) const COMMENTED: &str =
    "# mine\nscrollback_lines = 5000 # lines\n\n[font]\nfamily = \"Fira Code\" # good\n";

/// Helpers the writer's tests and this module's tests share.
#[cfg(test)]
pub(crate) mod test_support {
    use std::path::Path;

    use super::*;

    pub(crate) fn scroll() -> SettingEdit {
        tab_style("scroll")
    }

    pub(crate) fn tab_style(spelling: &str) -> SettingEdit {
        edit("tabs.style", Some(SettingValue::Str(spelling.into())))
    }

    pub(crate) fn tab_position(spelling: &str) -> SettingEdit {
        edit("tabs.position", Some(SettingValue::Str(spelling.into())))
    }

    pub(crate) fn font_size(px: f32) -> SettingEdit {
        edit("font.size_px", Some(SettingValue::from_f32(px)))
    }

    pub(crate) fn tray_enabled(on: bool) -> SettingEdit {
        edit("tray.enabled", Some(SettingValue::Bool(on)))
    }

    pub(crate) fn panel_width(px: f32) -> SettingEdit {
        edit("activity_panel.width_px", Some(SettingValue::from_f32(px)))
    }

    pub(crate) fn panel_open(on: bool) -> SettingEdit {
        edit(
            "activity_panel.open_for_agents",
            Some(SettingValue::Bool(on)),
        )
    }

    pub(crate) fn edit(key: &'static str, value: Option<SettingValue>) -> SettingEdit {
        SettingEdit {
            key,
            value,
            profile: None,
        }
    }

    /// The settings `text` loads to; it must have no error.
    pub(crate) fn loaded(text: &str) -> Settings {
        let l = parse(Path::new("config.toml"), text, &Settings::default());
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        l.settings
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::test_support::{
        edit, font_size, loaded, panel_open, panel_width, scroll, tab_position, tray_enabled,
    };
    use super::*;
    use crate::schema::keys::{
        Action, bindings, key_edit, parse_chord, save_rule_cases, set_action_chord,
    };
    use crate::schema::settings::{PanelSide, TabPosition, TabStyle};

    /// `edits` applied to `text`; the edit must be accepted.
    fn done(text: &str, edits: &[SettingEdit]) -> String {
        edit_text(Path::new("config.toml"), text, edits).unwrap()
    }

    /// `edit` applied to `text`; the edit must be accepted.
    fn changed(text: &str, edit: &SettingEdit) -> String {
        done(text, std::slice::from_ref(edit))
    }

    /// The error of an edit that must be refused.
    fn refused(text: &str, edits: &[SettingEdit]) -> ConfigError {
        edit_text(Path::new("config.toml"), text, edits).unwrap_err()
    }

    /// The text of the first error `text` has.
    fn first_error(text: &str) -> String {
        let l = parse(Path::new("config.toml"), text, &Settings::default());
        l.errors[0].to_string()
    }

    #[test]
    fn an_edit_is_accepted_beside_an_error_elsewhere() {
        let text = "# mine\n[keys]\n# keep me\nnew_tab = \"ctrl+\"  # broken\n\n[font]\nsize_px = 14.0 # px\n";
        let out = done(
            text,
            &[edit("font.size_px", Some(SettingValue::Float(16.0)))],
        );
        assert_eq!(
            out,
            "# mine\n[keys]\n# keep me\nnew_tab = \"ctrl+\"  # broken\n\n[font]\nsize_px = 16.0 # px\n"
        );
        // A key the file does not have yet, in a new table, below the bad one.
        let out = done(
            text,
            &[edit("tabs.style", Some(SettingValue::Str("scroll".into())))],
        );
        assert!(
            out.starts_with("# mine\n[keys]\n# keep me\nnew_tab = \"ctrl+\"  # broken\n\n[font]"),
            "{out}"
        );
        // A top-level key beside a bad table.
        let out = done(
            text,
            &[edit("scrollback_lines", Some(SettingValue::Int(500)))],
        );
        assert!(out.contains("new_tab = \"ctrl+\"  # broken\n"), "{out}");
        assert!(out.contains("scrollback_lines = 500"), "{out}");
    }

    #[test]
    fn an_edit_that_repairs_its_own_table_is_accepted() {
        let text = "[font]\nsize_px = 999 # too big\nfamily = \"Fira Code\"\n";
        // A set of the bad key.
        let out = done(
            text,
            &[edit("font.size_px", Some(SettingValue::Float(16.0)))],
        );
        assert_eq!(
            out,
            "[font]\nsize_px = 16.0 # too big\nfamily = \"Fira Code\"\n"
        );
        loaded(&out);
        // A remove of the bad key.
        let out = done(text, &[edit("font.size_px", None)]);
        assert_eq!(out, "[font]\nfamily = \"Fira Code\"\n");
        loaded(&out);
    }

    #[test]
    fn an_edit_into_a_still_broken_table_is_refused() {
        // A second bad key: the edit repairs one, the table stays broken, and
        // the error has its place in the new text.
        let text = "[font]\nsize_px = 999\nligatures = 3\n";
        let err = refused(
            text,
            &[edit("font.size_px", Some(SettingValue::Float(16.0)))],
        );
        assert_eq!(err.key(), Some("font"), "{err:?}");
        assert_eq!(
            err.to_string(),
            first_error("[font]\nsize_px = 16.0\nligatures = 3\n")
        );
        assert!(err.to_string().starts_with("config.toml:3:"), "{err}");
        // A remove of the bad key leaves the other.
        let err = refused(text, &[edit("font.size_px", None)]);
        assert_eq!(err.key(), Some("font"), "{err:?}");
        assert!(err.to_string().starts_with("config.toml:2:"), "{err}");
        // An edit that makes a good table bad, beside a bad one.
        let text = "[keys]\nnew_tab = \"ctrl+\"\n[font]\nsize_px = 14.0\n";
        let err = refused(
            text,
            &[edit("font.size_px", Some(SettingValue::Float(999.0)))],
        );
        assert_eq!(err.key(), Some("font"), "{err:?}");
        assert!(err.to_string().contains("font.size_px"), "{err}");
    }

    #[test]
    fn an_edit_that_breaks_another_key_is_refused() {
        // A profile's shortcut on Ctrl+Shift+K, which no action ships on.
        let logs = "[[profiles]]\nname = \"Logs\"\nshortcut = \"ctrl+shift+k\"\n";
        let take_k = || {
            edit(
                "keys.new_tab",
                Some(SettingValue::Str("ctrl+shift+k".into())),
            )
        };
        // `[keys]` takes the profile's chord: the edit's own key is fine, the
        // clash lands on `profiles`, which had no error.
        let text = format!("[keys]\nnew_tab = \"ctrl+shift+t\"\n\n{logs}");
        loaded(&text);
        let err = refused(&text, &[take_k()]);
        assert_eq!(err.key(), Some("profiles"), "{err:?}");
        assert!(err.to_string().contains("clashes"), "{err}");
        // The clash drops the file's profiles, so the profile `default_profile`
        // names is gone too: the first broken key in file order is returned.
        let text =
            format!("default_profile = \"Logs\"\n\n[keys]\nnew_tab = \"ctrl+shift+t\"\n\n{logs}");
        loaded(&text);
        let err = refused(&text, &[take_k()]);
        assert_eq!(err.key(), Some("default_profile"), "{err:?}");
        assert!(err.to_string().starts_with("config.toml:1:"), "{err}");
        // `profiles` already had an error (two profiles of one name): the
        // edit is accepted, as an edit beside an error elsewhere is.
        let text = format!("[keys]\nnew_tab = \"ctrl+shift+t\"\n\n{logs}{logs}");
        let before = parse(Path::new("config.toml"), &text, &Settings::default());
        assert!(
            before.errors.iter().all(|e| e.key() == Some("profiles")) && !before.errors.is_empty(),
            "{:?}",
            before.errors
        );
        let out = done(&text, &[take_k()]);
        assert!(out.contains("new_tab = \"ctrl+shift+k\""), "{out}");
        // An edit that repairs the pair: `[keys]` gives the chord back.
        let text = format!("[keys]\nnew_tab = \"ctrl+shift+k\"\n\n{logs}");
        let before = parse(Path::new("config.toml"), &text, &Settings::default());
        assert_eq!(
            before.errors[0].key(),
            Some("profiles"),
            "{:?}",
            before.errors
        );
        let out = done(
            &text,
            &[edit(
                "keys.new_tab",
                Some(SettingValue::Str("ctrl+shift+t".into())),
            )],
        );
        loaded(&out);
    }

    #[test]
    fn the_first_error_in_file_order_is_the_one_returned() {
        // Both touched keys fail afterwards; the batch lists the later one
        // first, so the order is the file's, not the batch's.
        let text = "scrollback_lines = 10\n[font]\nsize_px = 14.0\n";
        let err = refused(
            text,
            &[
                edit("font.size_px", Some(SettingValue::Float(999.0))),
                edit("scrollback_lines", Some(SettingValue::Int(2_000_000))),
            ],
        );
        assert_eq!(err.key(), Some("scrollback_lines"), "{err:?}");
        assert!(err.to_string().starts_with("config.toml:1:"), "{err}");
    }

    #[test]
    fn an_edit_into_a_table_with_an_unknown_key_is_refused() {
        let err = refused(
            "[font]\nbogus = 1\n",
            &[edit("font.family", Some(SettingValue::Str("X".into())))],
        );
        assert_eq!(err.key(), Some("font"), "{err:?}");
        assert!(err.to_string().contains("bogus"), "{err}");
    }

    #[test]
    fn a_top_level_edit_checks_its_own_key_only() {
        let text = "scrollback_lines = 500\nemoji_font = 3\n";
        let err = refused(text, &[edit("emoji_font", Some(SettingValue::Int(4)))]);
        assert_eq!(err.key(), Some("emoji_font"), "{err:?}");
        let out = done(
            text,
            &[edit("scrollback_lines", Some(SettingValue::Int(600)))],
        );
        assert_eq!(out, "scrollback_lines = 600\nemoji_font = 3\n");
    }

    #[test]
    fn an_edit_is_refused_when_the_text_is_not_toml() {
        let text = "[font\nsize_px = \n";
        let err = refused(text, &[scroll()]);
        assert!(matches!(err, ConfigError::Parse { .. }), "{err:?}");
        assert_eq!(err.key(), None);
    }

    #[test]
    fn an_edit_that_cannot_be_applied_is_refused_beside_an_error() {
        let text = "[keys]\nnew_tab = \"ctrl+\"\n[font]\nsize_px = 14.0\n";
        let err = refused(text, &[edit("a.b.c", None)]);
        assert!(matches!(err, ConfigError::Edit { .. }), "{err:?}");
    }

    #[test]
    fn a_batch_refused_in_one_edit_gives_nothing() {
        let text = "[font]\nsize_px = 14.0\n";
        let err = refused(
            text,
            &[
                edit("font.size_px", Some(SettingValue::Float(16.0))),
                edit("default_profile", Some(SettingValue::Str("nope".into()))),
            ],
        );
        assert_eq!(err.key(), Some("default_profile"), "{err:?}");
    }

    #[test]
    fn write_preserves_comments_and_layout() {
        let orig = "# my config\n\n[font]\nfamily = \"Fira Code\"  # the good one\n\n[colors]\nscheme = \"gruvbox-dark\"\n";
        let want = "# my config\n\n[font]\nfamily = \"Fira Code\"  # the good one\nsize_px = 16.0\n\n[colors]\nscheme = \"gruvbox-dark\"\n";
        assert_eq!(changed(orig, &font_size(16.0)), want);
    }

    #[test]
    fn write_keeps_the_trailing_comment_of_a_replaced_value() {
        assert_eq!(
            changed("[font]\nsize_px = 14.0  # mine\n", &font_size(16.0)),
            "[font]\nsize_px = 16.0  # mine\n"
        );
    }

    #[test]
    fn write_creates_a_missing_table_as_a_header() {
        assert_eq!(
            changed("scrollback_lines = 500\n", &font_size(16.0)),
            "scrollback_lines = 500\n\n[font]\nsize_px = 16.0\n"
        );
    }

    #[test]
    fn write_updates_inline_and_dotted_forms() {
        assert_eq!(
            changed("tabs = { style = \"wrap\" }\n", &scroll()),
            "tabs = { style = \"scroll\" }\n"
        );
        assert_eq!(
            changed("tabs.style = \"wrap\"\n", &scroll()),
            "tabs.style = \"scroll\"\n"
        );
    }

    #[test]
    fn a_key_added_to_an_inline_table_keeps_its_spacing() {
        let pos = tab_position("bottom");
        assert_eq!(
            changed("tabs = { style = \"wrap\" }\n", &pos),
            "tabs = { style = \"wrap\", position = \"bottom\" }\n"
        );
        assert_eq!(
            changed(
                "font = { size_px = 15.0 }\n",
                &edit("font.fallbacks", Some(list(&["A"])))
            ),
            "font = { size_px = 15.0, fallbacks = [\"A\"] }\n"
        );
        assert_eq!(
            changed("tabs = {}\n", &pos),
            "tabs = { position = \"bottom\" }\n"
        );
        assert_eq!(
            changed(
                "tabs = { style = \"wrap\", position = \"bottom\" }\n",
                &edit("tabs.position", None)
            ),
            "tabs = { style = \"wrap\" }\n"
        );
    }

    #[test]
    fn write_setting_sets_activity_panel_width() {
        let out = changed("[activity_panel]\nside = \"left\"\n", &panel_width(420.5));
        let s = loaded(&out);
        assert!((s.activity_panel.width_px - 420.5).abs() < f32::EPSILON);
        assert_eq!(s.activity_panel.side, PanelSide::Left);
    }

    #[test]
    fn write_setting_sets_whether_the_panel_opens_for_agents() {
        let out = changed("[activity_panel]\nside = \"left\"\n", &panel_open(true));
        let s = loaded(&out);
        assert!(s.activity_panel.open_for_agents);
        assert_eq!(s.activity_panel.side, PanelSide::Left);
        let e = panel_open(false);
        assert_eq!(
            (e.key, e.value),
            (
                "activity_panel.open_for_agents",
                Some(SettingValue::Bool(false))
            )
        );
    }

    #[test]
    fn activity_panel_width_out_of_range_is_refused() {
        let err = refused("[activity_panel]\nside = \"left\"\n", &[panel_width(100.0)]);
        assert!(matches!(err, ConfigError::Invalid { .. }), "{err:?}");
    }

    #[test]
    fn write_setting_sets_tab_position() {
        let s = loaded(&changed(
            "[tabs]\nstyle = \"scroll\"\n",
            &tab_position("bottom"),
        ));
        assert_eq!(s.tabs.position, TabPosition::Bottom);
        assert_eq!(s.tabs.style, TabStyle::Scroll);
    }

    #[test]
    fn written_file_loads_back() {
        let out = changed("", &scroll());
        let out = changed(&out, &font_size(18.5));
        let s = loaded(&out);
        assert_eq!(s.tabs.style, TabStyle::Scroll);
        assert!((s.font.size_px - 18.5).abs() < f32::EPSILON);
    }

    #[test]
    fn write_tray_enabled_keeps_the_rest_of_the_file() {
        assert_eq!(
            changed(
                "# mine\n[tray]\nenabled = true  # on\n\n[font]\nsize_px = 15.0\n",
                &tray_enabled(false)
            ),
            "# mine\n[tray]\nenabled = false  # on\n\n[font]\nsize_px = 15.0\n"
        );
        let out = changed("# c\nscrollback_lines = 500\n", &tray_enabled(false));
        assert_eq!(
            out,
            "# c\nscrollback_lines = 500\n\n[tray]\nenabled = false\n"
        );
        assert!(!loaded(&out).tray.enabled);
    }

    #[test]
    fn a_batch_applies_every_edit_in_one_write() {
        let out = done(
            COMMENTED,
            &[
                edit("font.size_px", Some(SettingValue::Float(16.0))),
                edit("tabs.style", Some(SettingValue::Str("scroll".into()))),
                edit("scrollback_lines", Some(SettingValue::Int(20000))),
            ],
        );
        assert_eq!(
            out,
            "# mine\nscrollback_lines = 20000 # lines\n\n[font]\nfamily = \"Fira Code\" # good\nsize_px = 16.0\n\n[tabs]\nstyle = \"scroll\"\n"
        );
    }

    #[test]
    fn a_top_level_key_lands_before_the_first_table() {
        let out = done(
            "[font]\nsize_px = 14.0\n",
            &[edit(
                "emoji_font",
                Some(SettingValue::Str("Twemoji".into())),
            )],
        );
        let key = out.find("emoji_font").unwrap();
        assert!(key < out.find("[font]").unwrap(), "{out}");
        assert_eq!(loaded(&out).emoji_font, "Twemoji");
    }

    #[test]
    fn removing_a_key_keeps_the_rest() {
        let out = done(COMMENTED, &[edit("font.family", None)]);
        assert_eq!(out, "# mine\nscrollback_lines = 5000 # lines\n\n[font]\n");
        loaded(&out);
    }

    #[test]
    fn removing_a_missing_key_changes_nothing() {
        let out = done(
            COMMENTED,
            &[
                edit("font.size_px", None),
                edit("nothing.here", None),
                edit("emoji_font", None),
            ],
        );
        assert_eq!(out, COMMENTED);
    }

    #[test]
    fn removing_from_an_inline_table_keeps_it_inline() {
        assert_eq!(
            done(
                "font = { family = \"X\", size_px = 15.0 }\n",
                &[edit("font.family", None)]
            ),
            "font = { size_px = 15.0 }\n"
        );
    }

    #[test]
    fn floats_are_written_in_shortest_form() {
        let out = done(
            "",
            &[
                edit("font.size_px", Some(SettingValue::Float(14.1))),
                edit("window.opacity", Some(SettingValue::Float(0.85))),
            ],
        );
        assert!(out.contains("size_px = 14.1\n"), "{out}");
        assert!(out.contains("opacity = 0.85\n"), "{out}");
    }

    #[test]
    fn a_bad_key_is_an_error_not_a_panic() {
        for key in ["", "a.b.c", ".x", "x."] {
            let err = refused(COMMENTED, &[edit(key, None)]);
            assert!(matches!(err, ConfigError::Edit { .. }), "{err:?}");
        }
    }

    #[test]
    fn a_root_key_that_is_a_table_is_not_removed_or_replaced() {
        for value in [None, Some(SettingValue::Str("x".into()))] {
            let err = refused(COMMENTED, &[edit("font", value)]);
            assert!(matches!(err, ConfigError::Edit { .. }), "{err:?}");
        }
    }

    #[test]
    fn a_root_table_or_array_of_tables_is_not_removed_or_replaced() {
        for (key, text) in [
            ("font", "font = { size_px = 15.0 }\n"),
            ("profiles", "profiles = [{ name = \"a\" }]\n"),
            ("profiles", "[[profiles]]\nname = \"a\"\n"),
        ] {
            for value in [
                None,
                Some(SettingValue::Str("x".into())),
                Some(SettingValue::List(vec!["x".into()])),
            ] {
                let err = refused(text, &[edit(key, value.clone())]);
                assert!(
                    matches!(err, ConfigError::Edit { .. }),
                    "{key} {value:?}: {err:?}"
                );
            }
        }
    }

    fn list(items: &[&str]) -> SettingValue {
        SettingValue::List(items.iter().map(|s| (*s).to_owned()).collect())
    }

    #[test]
    fn a_list_is_written_as_an_array() {
        let out = changed(
            "",
            &edit(
                "font.fallbacks",
                Some(list(&["Noto Sans CJK JP", "Symbols Nerd Font Mono"])),
            ),
        );
        assert_eq!(
            out,
            "[font]\nfallbacks = [\"Noto Sans CJK JP\", \"Symbols Nerd Font Mono\"]\n"
        );
        assert_eq!(
            loaded(&out).font.fallbacks,
            ["Noto Sans CJK JP", "Symbols Nerd Font Mono"]
        );
    }

    #[test]
    fn special_characters_in_a_list_round_trip() {
        // Written through `to_toml` directly: `edit_text` refuses the empty
        // name, as the loader does.
        let items = ["a\"b", r"c\d", "日本", ""];
        let mut doc = DocumentMut::new();
        doc["fallbacks"] = Item::Value(list(&items).to_toml());
        let out = doc.to_string();
        let doc: DocumentMut = out.parse().unwrap();
        let back: Vec<&str> = doc["fallbacks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(back, items);
    }

    #[test]
    fn a_root_string_array_is_one_setting() {
        let text = "shell = [\"zsh\"] # mine\n\n[font]\nsize_px = 15.0\n";
        assert_eq!(
            changed(text, &edit("shell", Some(list(&["fish", "-l"])))),
            "shell = [\"fish\", \"-l\"] # mine\n\n[font]\nsize_px = 15.0\n"
        );
        let out = changed(text, &edit("shell", None));
        assert!(!out.contains("shell"), "{out}");
        assert!(out.ends_with("[font]\nsize_px = 15.0\n"), "{out}");
        assert_eq!(
            changed("shell = []\n", &edit("shell", Some(list(&["fish"])))),
            "shell = [\"fish\"]\n"
        );
    }

    #[test]
    fn a_root_array_with_a_non_string_item_can_be_repaired() {
        // `shell = ["zsh", 1]` is a loader error; the dialog must be able to
        // replace or remove it.
        let text = "shell = [\"zsh\", 1]\n";
        assert_eq!(
            changed(text, &edit("shell", Some(list(&["fish"])))),
            "shell = [\"fish\"]\n"
        );
        assert_eq!(changed(text, &edit("shell", None)), "");
    }

    #[test]
    fn a_list_edits_inline_and_dotted_forms() {
        let e = edit("font.fallbacks", Some(list(&["B"])));
        assert_eq!(
            changed("font = { size_px = 15.0, fallbacks = [\"A\"] }\n", &e),
            "font = { size_px = 15.0, fallbacks = [\"B\"] }\n"
        );
        assert_eq!(
            changed("font.size_px = 15.0\nfont.fallbacks = [\"A\"]\n", &e),
            "font.size_px = 15.0\nfont.fallbacks = [\"B\"]\n"
        );
    }

    #[test]
    fn a_multi_line_list_is_replaced_whole() {
        let text = "[font]\nfallbacks = [\n  \"A\", # first\n  \"B\",\n] # mine\n";
        assert_eq!(
            changed(text, &edit("font.fallbacks", Some(list(&["B", "A"])))),
            "[font]\nfallbacks = [\"B\", \"A\"] # mine\n"
        );
    }

    #[test]
    fn an_empty_emoji_font_is_accepted() {
        // What the dialog writes when the field is cleared: it removes the key.
        let cleared = crate::entry("emoji_font")
            .unwrap()
            .edit(&SettingValue::Str(String::new()));
        assert_eq!(cleared.value, None);
        // An edit to "" is accepted, and the file it makes loads with no error.
        let out = done(
            "emoji_font = \"Twemoji\"\n",
            &[edit("emoji_font", Some(SettingValue::Str(String::new())))],
        );
        assert_eq!(out, "emoji_font = \"\"\n");
        assert_eq!(
            loaded(&out).emoji_font,
            crate::schema::settings::DEFAULT_EMOJI_FONT
        );
    }

    #[test]
    fn key_edits_load_as_set_action_chord_says() {
        for (action, chord, _) in save_rule_cases() {
            let out = done("", &[key_edit(action, chord.as_ref())]);
            let mut want = Settings::default();
            set_action_chord(&mut want.keys, action, chord.as_ref());
            assert_eq!(loaded(&out), want, "{}: {out}", action.name());
        }
    }

    #[test]
    fn a_keys_edit_keeps_the_table_s_comments() {
        let text = "[keys]\n# mine\nfind = \"ctrl+shift+k\" # k\n";
        let out = done(text, &[key_edit(Action::Copy, None)]);
        assert_eq!(
            out,
            "[keys]\n# mine\nfind = \"ctrl+shift+k\" # k\ncopy = \"none\"\n"
        );
        loaded(&out);
    }

    #[test]
    fn a_keys_edit_into_inline_or_dotted_keys() {
        for (text, want) in [
            (
                "keys = { find = \"f5\" }\n",
                "keys = { find = \"f5\", copy = \"none\" }\n",
            ),
            (
                "keys.find = \"f5\"\n",
                "keys.find = \"f5\"\nkeys.copy = \"none\"\n",
            ),
        ] {
            let out = done(text, &[key_edit(Action::Copy, None)]);
            assert_eq!(out, want);
            let b = bindings(&loaded(&out).keys).unwrap();
            let chord = |action| b.iter().find(|(_, a)| *a == action).map(|(c, _)| c);
            assert_eq!(chord(Action::Find), Some(&parse_chord("f5").unwrap()));
            assert_eq!(chord(Action::Copy), None, "{out}");
        }
    }

    /// Two hand-written profiles, each with a shortcut and comments.
    const TWO_PROFILES: &str = "# profiles\n[[profiles]]\nname = \"Logs\" # logs\nshortcut = \"ctrl+shift+j\" # mine\n\n# notes\n[[profiles]]\nname = \"Notes\"\nshortcut = \"ctrl+shift+k\" # also mine\nicon = \"N\" # n\n";

    fn notes_shortcut(value: Option<SettingValue>) -> SettingEdit {
        SettingEdit::in_profile("Notes", "profiles.shortcut", value)
    }

    fn str_value(s: &str) -> SettingValue {
        SettingValue::Str(s.into())
    }

    #[test]
    fn a_profile_edit_changes_only_that_profile() {
        loaded(TWO_PROFILES);
        let out = done(TWO_PROFILES, &[notes_shortcut(None)]);
        assert_eq!(
            out,
            TWO_PROFILES.replace("shortcut = \"ctrl+shift+k\" # also mine\n", "")
        );
        loaded(&out);
        let out = done(TWO_PROFILES, &[notes_shortcut(Some(str_value("alt+f2")))]);
        assert_eq!(
            out,
            TWO_PROFILES.replace("\"ctrl+shift+k\" # also", "\"alt+f2\" # also")
        );
        loaded(&out);
        // A profile with no shortcut takes one at its table's end.
        let text = "[[profiles]]\nname = \"Logs\"\n\n[[profiles]]\nname = \"Notes\" # n\n";
        assert_eq!(
            done(text, &[notes_shortcut(Some(str_value("alt+f2")))]),
            "[[profiles]]\nname = \"Logs\"\n\n[[profiles]]\nname = \"Notes\" # n\nshortcut = \"alt+f2\"\n"
        );
        // The inline form, `profiles = [{ … }]`.
        let text = "profiles = [{ name = \"Logs\" }, { name = \"Notes\", shortcut = \"ctrl+shift+k\" }] # mine\n";
        assert_eq!(
            done(text, &[notes_shortcut(None)]),
            "profiles = [{ name = \"Logs\" }, { name = \"Notes\" }] # mine\n"
        );
        assert_eq!(
            done(
                text,
                &[SettingEdit::in_profile(
                    "Logs",
                    "profiles.shortcut",
                    Some(str_value("alt+f2"))
                )]
            ),
            "profiles = [{ name = \"Logs\", shortcut = \"alt+f2\" }, { name = \"Notes\", shortcut = \"ctrl+shift+k\" }] # mine\n"
        );
    }

    #[test]
    fn a_profile_edit_for_a_missing_profile_is_refused() {
        for text in [TWO_PROFILES, COMMENTED, ""] {
            for value in [None, Some(str_value("alt+f2"))] {
                let err = refused(
                    text,
                    &[SettingEdit::in_profile("Nope", "profiles.shortcut", value)],
                );
                assert!(matches!(err, ConfigError::Edit { .. }), "{err:?}");
                assert!(err.to_string().contains("\"Nope\""), "{err}");
            }
        }
    }

    #[test]
    fn a_profile_edit_outside_profiles_is_refused() {
        for key in ["font.size_px", "profiles", "profiles.a.b", "shortcut"] {
            let err = refused(TWO_PROFILES, &[SettingEdit::in_profile("Notes", key, None)]);
            assert!(matches!(err, ConfigError::Edit { .. }), "{key}: {err:?}");
        }
    }

    #[test]
    fn freeing_a_profile_s_chord_and_taking_it_is_one_save() {
        let k = parse_chord("ctrl+shift+k").unwrap();
        let take = key_edit(Action::Find, Some(&k));
        let out = done(TWO_PROFILES, &[take.clone(), notes_shortcut(None)]);
        let b = bindings(&loaded(&out).keys).unwrap();
        assert!(b.contains(&(k, Action::Find)), "{out}");
        // Taking it alone breaks `[[profiles]]`, which had no error.
        let err = refused(TWO_PROFILES, &[take]);
        assert_eq!(err.key(), Some("profiles"), "{err:?}");
    }
}
