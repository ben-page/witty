//! The Shortcuts page's filter: whether a row shows for the filter's text,
//! by its name or by keys of its chord in either spelling.

use witty_config::{Chord, chord_spelling, parse_chord};

use crate::chords::chord_keys;

/// Whether the Shortcuts page's filter `query` shows a row named `name`
/// with the chord `chord`, case-insensitively: `query` is part of the name,
/// or it reads as keys of the chord, spelled as the page shows them
/// (`Ctrl+Shift+PgUp`) or as `config.toml` does (`ctrl+shift+pageup`). A
/// row with no chord matches on `shown`, what it shows instead (`None`,
/// `Automatic (none free)`). An empty `query` shows every row.
///
/// Keys of a chord: the query's keys, split at `+`, match a run of the
/// chord's keys, each whole but the last, which may be the start of one
/// (so typing toward a chord never empties the list): `ctrl+sh` and
/// `ctrl+shift+ta` find Ctrl+Shift+Tab. A last key that is already a key
/// name matches only that key, or the start of a modifier: `ctrl+shift+t`
/// finds Ctrl+Shift+T and not Ctrl+Shift+Tab, `ctrl+a` finds Ctrl+Alt+1.
pub(crate) fn filter_matches(query: &str, name: &str, chord: Option<&Chord>, shown: &str) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() || name.to_lowercase().contains(&q) {
        return true;
    }
    let Some(chord) = chord else {
        return shown.to_lowercase().contains(&q);
    };
    let parts: Vec<&str> = q.split('+').map(str::trim).collect();
    let shown: Vec<String> = chord_keys(chord).iter().map(|k| k.to_lowercase()).collect();
    let spelled = chord_spelling(chord);
    let spelled: Vec<&str> = spelled.split('+').collect();
    keys_match(&parts, &shown) || keys_match(&parts, &spelled)
}

/// The modifier keys, as both spellings name them.
const MODIFIERS: [&str; 3] = ["ctrl", "alt", "shift"];

/// Whether the query's keys `parts` match a run of the chord's `keys` (both
/// lowercase), as [`filter_matches`] says.
fn keys_match<K: AsRef<str>>(parts: &[&str], keys: &[K]) -> bool {
    let Some((last, whole)) = parts.split_last() else {
        return false;
    };
    let Some(starts) = keys.len().checked_sub(parts.len()) else {
        return false;
    };
    (0..=starts).any(|i| {
        let run = &keys[i..i + parts.len()];
        whole.iter().zip(run).all(|(p, k)| *p == k.as_ref())
            && run
                .last()
                .is_some_and(|k| last_key_matches(last, k.as_ref()))
    })
}

/// Whether the query's last key `part` matches the chord's key `key`.
fn last_key_matches(part: &str, key: &str) -> bool {
    // A key name as either spelling has it: a modifier, a key `parse_chord`
    // takes, or the page's PgUp and PgDn.
    let complete = MODIFIERS.contains(&part)
        || matches!(part, "pgup" | "pgdn")
        || (!part.is_empty() && parse_chord(part).is_ok());
    if complete {
        part == key || (MODIFIERS.contains(&key) && key.starts_with(part))
    } else {
        key.starts_with(part)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(s: &str) -> Chord {
        parse_chord(s).unwrap()
    }

    #[test]
    fn the_filter_matches_a_name_or_keys_of_a_chord() {
        let t = c("ctrl+shift+t");
        let tab = c("ctrl+shift+tab");
        let page_up = c("ctrl+shift+pageup");
        let f12 = c("f12");
        let go_to = c("ctrl+alt+1");
        for (query, name, chord, shown) in [
            ("", "New Tab", Some(&t), true),
            ("  ", "New Tab", Some(&t), true),
            ("new", "New Tab", Some(&t), true),
            ("TAB", "New Tab", Some(&t), true),
            ("ctrl+shift+t", "New Tab", Some(&t), true),
            ("CTRL+SHIFT+T", "New Tab", Some(&t), true),
            ("ctrl+shift+t", "Previous Tab", Some(&tab), false),
            ("shift+tab", "Previous Tab", Some(&tab), true),
            ("trl", "Find", Some(&c("ctrl+shift+f")), false),
            ("split", "Copy", Some(&c("ctrl+shift+c")), false),
            // Typed partly: whole keys, then the start of one.
            ("c", "Previous Tab", Some(&tab), true),
            ("ctrl+sh", "Previous Tab", Some(&tab), true),
            ("ctrl+shift", "Previous Tab", Some(&tab), true),
            ("ctrl+shift+", "Previous Tab", Some(&tab), true),
            ("ctrl+shift+ta", "Previous Tab", Some(&tab), true),
            ("ctrl+shift+ta", "New Tab", Some(&t), false),
            ("ctr+shift", "Previous Tab", Some(&tab), false),
            ("ctrl+a", "Go to Tab 1", Some(&go_to), true),
            ("f1", "Scratch", Some(&f12), false),
            ("f12", "Scratch", Some(&f12), true),
            // Either spelling: the page's PgUp, the file's pageup.
            ("ctrl+shift+pgup", "Move", Some(&page_up), true),
            ("ctrl+shift+pageup", "Move", Some(&page_up), true),
            ("shift+page", "Move", Some(&page_up), true),
            ("ctrl+shift+pagedown", "Move", Some(&page_up), false),
            // No chord: what the row shows.
            ("none", "Paste Raw", None, true),
            ("NONE", "Notes", None, true),
            ("ctrl", "Paste Raw", None, false),
        ] {
            let text = if chord.is_some() {
                ""
            } else {
                "Automatic (none free)"
            };
            let shown_text = if name == "Paste Raw" { "None" } else { text };
            assert_eq!(
                filter_matches(query, name, chord, shown_text),
                shown,
                "{query:?} on {name} {chord:?}"
            );
        }
    }
}
