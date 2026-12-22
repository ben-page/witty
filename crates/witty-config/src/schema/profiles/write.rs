//! Writing the whole `[[profiles]]` list from one edit
//! ([`crate::SettingValue::Profiles`]), in place or as new tables.
//!
//! When the file's profiles are the writes' `was` profiles, by name and in
//! order, only the changed keys of the changed tables are set or removed, so
//! every other byte stays; an emptied `env` goes, a `[profiles.env]` header
//! and its comments included. A file with no `profiles` counts the built-ins
//! as its list: unchanged, they write nothing; changed, they are written
//! whole. An append preserves existing tables. Otherwise (a delete or reorder) the list is rewritten where
//! the first table was, keeping the comment above its header, or past the
//! file's last table when it had none; an inline `profiles = [...]` stays
//! inline. Each table holds its keys in the docs' order, and a key at its
//! default is left out. Comments inside rewritten tables are lost. An empty
//! list is refused: it would write nothing, and the built-ins would apply.

use toml_edit::{ArrayOfTables, Decor, DocumentMut, InlineTable, Item, Table, TableLike, Value};

use super::{PROFILES, Profile, ProfileCwd, ProfileSplit};
use crate::schema::toml_table::{remove_in, set_toml_in};

/// The profiles' tables in file order, each with whether it is an inline
/// table: the `[[profiles]]` tables, or the inline tables in `profiles = [{
/// … }]` (an item that is not a table is skipped). `None` when `profiles` is
/// neither.
fn profile_tables(doc: &mut DocumentMut) -> Option<Vec<(&mut dyn TableLike, bool)>> {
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

/// One profile of a `profiles` edit ([`crate::SettingValue::Profiles`]): as
/// the dialog last read it from the file (`was`; `None` for a profile the
/// file did not have), and as it is now.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileWrite {
    /// The profile as the dialog read it; `None` for a new profile.
    pub was: Option<Profile>,
    /// The profile as it is now.
    pub now: Profile,
}

impl ProfileWrite {
    /// A profile that was `was` and is now `now`.
    #[must_use]
    pub fn new(was: Option<Profile>, now: Profile) -> Self {
        Self { was, now }
    }
}

/// A profile's key, for [`key_value`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Name,
    Icon,
    Command,
    Cwd,
    Env,
    Shortcut,
    Agent,
    Split,
    Schemes,
}

impl Key {
    /// Every key, in the docs' order: a rewritten table's order.
    const ALL: [Self; 9] = [
        Self::Name,
        Self::Icon,
        Self::Command,
        Self::Cwd,
        Self::Env,
        Self::Shortcut,
        Self::Agent,
        Self::Split,
        Self::Schemes,
    ];

    /// The key's name in a `[[profiles]]` table.
    fn name(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Icon => "icon",
            Self::Command => "command",
            Self::Cwd => "cwd",
            Self::Env => "env",
            Self::Shortcut => "shortcut",
            Self::Agent => "agent",
            Self::Split => "split",
            Self::Schemes => "schemes",
        }
    }
}

/// `p`'s value of `key` as TOML; `None` when it is at its default (no
/// value, `cwd` Current, an empty `env`), so the key is left out. `env` is an
/// inline table. Both the in-place and the rewrite path use it.
fn key_value(p: &Profile, key: Key) -> Option<Value> {
    let text = |s: &Option<String>| s.as_deref().map(Value::from);
    match key {
        Key::Name => Some(Value::from(p.name.as_str())),
        Key::Icon => text(&p.icon),
        Key::Command => p
            .command
            .as_ref()
            .map(|c| Value::Array(c.iter().map(String::as_str).collect())),
        Key::Cwd => match &p.cwd {
            ProfileCwd::Current => None,
            ProfileCwd::Fixed(dir) => Some(Value::from(dir.as_str())),
        },
        Key::Env => (!p.env.is_empty()).then(|| {
            Value::InlineTable(
                p.env
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect::<InlineTable>(),
            )
        }),
        Key::Shortcut => text(&p.shortcut),
        Key::Agent => text(&p.agent),
        Key::Schemes => p
            .schemes
            .as_ref()
            .map(|pair| Value::Array(pair.iter().map(String::as_str).collect())),
        Key::Split => p.split.map(|s| {
            Value::from(match s {
                ProfileSplit::Duplicate => "duplicate",
                ProfileSplit::Default => "default",
            })
        }),
    }
}

/// Whether `a` and `b` differ at `key`. A fresh value has no decor, so its
/// text is its value.
fn differs(a: &Profile, b: &Profile, key: Key) -> bool {
    let text = |p| key_value(p, key).map(|v| v.to_string());
    text(a) != text(b)
}

/// The profile list as one inline array of inline tables:
/// [`crate::SettingValue::Profiles`] as a value.
pub(in crate::schema) fn profiles_value(writes: &[ProfileWrite]) -> Value {
    Value::Array(
        writes
            .iter()
            .map(|w| {
                Key::ALL
                    .into_iter()
                    .filter_map(|k| Some((k.name(), key_value(&w.now, k)?)))
                    .collect::<InlineTable>()
            })
            .collect(),
    )
}

/// `p` as a new `[[profiles]]` table.
fn profile_header_table(p: &Profile) -> Table {
    let mut t = Table::new();
    for k in Key::ALL {
        if let Some(v) = key_value(p, k) {
            t.insert(k.name(), Item::Value(v));
        }
    }
    t
}

/// Writes `writes` into `doc`'s `profiles`. The file's list is its profiles'
/// names, or the built-ins' when it has no `profiles`. When the writes'
/// `was` names are that list, in order, an unchanged list writes nothing, a
/// file's tables change in place, and the built-ins are written whole.
/// Anything else rewrites the list. A list the loader refuses is left to
/// `edit_text`'s check after the edit.
///
/// # Errors
/// An empty list: the loader's rule, which an empty array of tables would
/// not show (it writes nothing, and the built-ins apply).
pub(in crate::schema) fn write_profiles(
    doc: &mut DocumentMut,
    writes: &[ProfileWrite],
    builtins: &[Profile],
) -> Result<(), String> {
    if writes.is_empty() {
        return Err("profiles must contain at least one profile".to_owned());
    }
    let was = writes
        .iter()
        .map(|w| w.was.as_ref().map(|p| p.name.as_str()));
    let same_list = match file_names(doc) {
        FileList::Absent => builtins.iter().map(|p| Some(p.name.as_str())).eq(was),
        FileList::Tables(names) => {
            let n = names.len();
            if writes.len() > n
                && writes[..n]
                    .iter()
                    .zip(&names)
                    .all(|(w, name)| w.was.as_ref() == Some(&w.now) && w.now.name == *name)
                && writes[n..].iter().all(|w| w.was.is_none())
            {
                append(doc, &writes[n..]);
                return Ok(());
            }
            names.iter().map(|n| Some(n.as_str())).eq(was)
        }
        FileList::Other => false,
    };
    if same_list && writes.iter().all(|w| w.was.as_ref() == Some(&w.now)) {
        return Ok(());
    }
    match profile_tables(doc).filter(|_| same_list) {
        Some(tables) => in_place(tables, writes),
        None => rewrite(doc, writes),
    }
    Ok(())
}

/// A pure append leaves every existing table and its comments in place.
fn append(doc: &mut DocumentMut, added: &[ProfileWrite]) {
    match doc.get_mut(PROFILES) {
        Some(Item::ArrayOfTables(tables)) => {
            for w in added {
                tables.push(profile_header_table(&w.now));
            }
        }
        Some(Item::Value(Value::Array(array))) => {
            if let Value::Array(new) = profiles_value(added) {
                for value in new {
                    array.push(value);
                }
            }
        }
        _ => unreachable!("file_names found tables"),
    }
}

/// What the file holds at `profiles`.
enum FileList {
    /// No `profiles` key: the built-ins apply.
    Absent,
    /// A list of tables (`[[profiles]]` or inline), each table's `name`.
    Tables(Vec<String>),
    /// Anything else (a loader error), a table with no `name` string
    /// included: no write's `was` names it.
    Other,
}

fn file_names(doc: &DocumentMut) -> FileList {
    let name = |t: &dyn TableLike| t.get("name").and_then(Item::as_str).map(str::to_owned);
    let names: Option<Vec<String>> = match doc.get(PROFILES) {
        None => return FileList::Absent,
        Some(Item::ArrayOfTables(tables)) => tables.iter().map(|t| name(t)).collect(),
        Some(Item::Value(Value::Array(a))) => a
            .iter()
            .map(|v| v.as_inline_table().and_then(|t| name(t)))
            .collect(),
        Some(_) => None,
    };
    names.map_or(FileList::Other, FileList::Tables)
}

/// Sets or removes each key that differs between a write's `was` and `now`
/// in its table, table *i* for write *i*: by place, not name, so two
/// profiles can swap names in one save.
fn in_place(tables: Vec<(&mut dyn TableLike, bool)>, writes: &[ProfileWrite]) {
    for ((tl, inline), w) in tables.into_iter().zip(writes) {
        let Some(was) = &w.was else { continue };
        for key in Key::ALL {
            if key == Key::Env {
                edit_env(tl, inline, was, &w.now);
            } else if differs(was, &w.now, key) {
                match key_value(&w.now, key) {
                    Some(v) => set_toml_in(tl, inline, key.name(), v),
                    None => remove_in(tl, inline, key.name()),
                }
            }
        }
    }
}

/// Sets or removes each changed `env` variable inside the profile's own
/// `env`, in its form (an inline table, a `[profiles.env]` sub-table or
/// dotted keys). A profile with no `env` table takes an inline one, and an
/// emptied `env` is removed (its default).
fn edit_env(tl: &mut dyn TableLike, inline: bool, was: &Profile, now: &Profile) {
    if was.env == now.env {
        return;
    }
    let env_key = Key::Env.name();
    let Some(new) = key_value(now, Key::Env) else {
        remove_in(tl, inline, env_key);
        return;
    };
    let env_inline = tl.get(env_key).is_some_and(Item::is_inline_table);
    let Some(env) = tl.get_mut(env_key).and_then(Item::as_table_like_mut) else {
        set_toml_in(tl, inline, env_key, new);
        return;
    };
    for (k, v) in &now.env {
        if was.env.get(k) != Some(v) {
            set_toml_in(env, env_inline, k, Value::from(v.as_str()));
        }
    }
    for k in was.env.keys().filter(|k| !now.env.contains_key(*k)) {
        remove_in(env, env_inline, k);
    }
}

/// Replaces the list with the writes' `now` profiles where it was. An
/// inline `profiles = [...]` stays an inline array, keeping its decor. New
/// tables take the first old table's place and the comment above its
/// header; with no old table, they go at the file's end, past its last
/// table.
fn rewrite(doc: &mut DocumentMut, writes: &[ProfileWrite]) {
    let end = last_position(doc.as_table()).map(|p| (Some(p + 1), Decor::default()));
    let first = match doc.get(PROFILES) {
        Some(Item::Value(_)) => {
            set_toml_in(doc.as_table_mut(), false, PROFILES, profiles_value(writes));
            return;
        }
        Some(Item::ArrayOfTables(old)) => old.get(0),
        Some(Item::Table(old)) => Some(old),
        _ => None,
    }
    .map(|t| (t.position(), t.decor().clone()))
    .or(end);
    let mut tables = ArrayOfTables::new();
    for (i, w) in writes.iter().enumerate() {
        let mut t = profile_header_table(&w.now);
        if let Some((position, decor)) = &first {
            t.set_position(*position);
            if i == 0 {
                *t.decor_mut() = decor.clone();
            }
        }
        tables.push(t);
    }
    doc.insert(PROFILES, Item::ArrayOfTables(tables));
}

/// The highest position of `t`'s tables, at any depth: where the file's
/// last table header is. `None` with no positioned table.
fn last_position(t: &Table) -> Option<isize> {
    let below = t.iter().filter_map(|(_, item)| match item {
        Item::Table(sub) => last_position(sub).max(sub.position()),
        Item::ArrayOfTables(subs) => subs
            .iter()
            .filter_map(|sub| last_position(sub).max(sub.position()))
            .max(),
        _ => None,
    });
    below.max()
}

#[cfg(test)]
mod tests;
