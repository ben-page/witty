//! Edits of one TOML table that keep its formatting: set a key, remove a key.
//! Shared by [`super::edit`] and the profile writer.

use toml_edit::{Item, TableLike, Value};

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
