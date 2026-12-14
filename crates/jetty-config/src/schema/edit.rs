//! The pure edit of the config file's text: the edits the client makes, and
//! [`edit_text`], which applies them keeping everything else byte for byte.

use std::path::Path;

use toml_edit::{DocumentMut, Item, Table, TableLike, Value};

use crate::ConfigError;
use crate::schema::profiles::{ProfileWrite, profiles_value, write_profiles};
use crate::schema::settings::{Settings, line_col, parse};

/// A value the config file holds: a scalar, a list of strings, or the whole
/// profile list.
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
    /// The whole profile list, each as the dialog read it and as it is now:
    /// the value of the key `profiles` alone.
    Profiles(Vec<ProfileWrite>),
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
            Self::Profiles(writes) => profiles_value(writes),
        }
    }
}

/// The key of a profile's own shortcut, for [`SettingEdit::in_profile`].
pub const PROFILE_SHORTCUT_KEY: &str = "profiles.shortcut";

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
/// ([`profile_table`]); a missing profile is refused. The key `profiles`
/// takes [`SettingValue::Profiles`] alone, and the profile writer writes it
/// ([`write_profiles`]); no other key takes that value.
fn apply(doc: &mut DocumentMut, edit: &SettingEdit) -> Result<(), String> {
    if matches!(edit.value, Some(SettingValue::Profiles(_)))
        && (edit.key != PROFILES || edit.profile.is_some())
    {
        return Err(format!("{:?} does not take a list of profiles", edit.key));
    }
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
    if table.is_none() && key == PROFILES {
        return match &edit.value {
            Some(SettingValue::Profiles(writes)) => write_profiles(doc, writes),
            _ => Err(format!("{PROFILES} takes the whole list of profiles")),
        };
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
pub(in crate::schema) const PROFILES: &str = "profiles";

/// The table of the profile named `name`, and whether it is an inline table:
/// the first of [`profile_tables`] whose `name` is `name`. `None` when there
/// is none.
fn profile_table<'a>(
    doc: &'a mut DocumentMut,
    name: &str,
) -> Option<(&'a mut dyn TableLike, bool)> {
    profile_tables(doc)?
        .into_iter()
        .find(|(t, _)| t.get("name").and_then(Item::as_str) == Some(name))
}

/// The profiles' tables in file order, each with whether it is an inline
/// table: the `[[profiles]]` tables, or the inline tables in `profiles = [{
/// … }]` (an item that is not a table is skipped). `None` when `profiles` is
/// neither.
pub(in crate::schema) fn profile_tables(
    doc: &mut DocumentMut,
) -> Option<Vec<(&mut dyn TableLike, bool)>> {
    match doc.get_mut(PROFILES)? {
        Item::ArrayOfTables(tables) => Some(
            tables
                .iter_mut()
                .map(|t| (t as &mut dyn TableLike, false))
                .collect(),
        ),
        Item::Value(Value::Array(values)) => Some(
            values
                .iter_mut()
                .filter_map(Value::as_inline_table_mut)
                .map(|t| (t as &mut dyn TableLike, true))
                .collect(),
        ),
        _ => None,
    }
}

/// Sets `key` in `tl` to `value` ([`set_toml_in`]).
fn set_in(tl: &mut dyn TableLike, inline: bool, key: &str, value: &SettingValue) {
    set_toml_in(tl, inline, key, value.to_toml());
}

/// Sets `key` in `tl` to `new`. A replaced value keeps its decor; a new key
/// goes last, and in an `inline` table it takes the old last value's suffix
/// (the space before `}`), so the comma follows that value directly.
pub(in crate::schema) fn set_toml_in(
    tl: &mut dyn TableLike,
    inline: bool,
    key: &str,
    mut new: Value,
) {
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
pub(in crate::schema) fn remove_in(tl: &mut dyn TableLike, inline: bool, key: &str) {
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

    /// `edits` applied to `text`; the edit must be accepted.
    pub(crate) fn done(text: &str, edits: &[SettingEdit]) -> String {
        edit_text(Path::new("config.toml"), text, edits).unwrap()
    }

    /// The error of an edit that must be refused.
    pub(crate) fn refused(text: &str, edits: &[SettingEdit]) -> ConfigError {
        edit_text(Path::new("config.toml"), text, edits).unwrap_err()
    }

    /// The settings `text` loads to; it must have no error.
    pub(crate) fn loaded(text: &str) -> Settings {
        let l = parse(Path::new("config.toml"), text, &Settings::default());
        assert!(l.errors.is_empty(), "{:?}", l.errors);
        l.settings
    }
}

#[cfg(test)]
mod tests;
