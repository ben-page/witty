//! Display text for configured chords ("Ctrl+Shift+T"); egui-free, so the command table and menu tree can use it.

use witty_config::{Action, Chord};

/// "Ctrl+Shift+T"-style text for the chord bound to `action`.
#[must_use]
pub fn chord_label(bindings: &[(Chord, Action)], action: Action) -> Option<String> {
    let (chord, _) = bindings.iter().find(|(_, a)| *a == action)?;
    Some(chord_text(chord))
}

/// "Ctrl+Shift+L"-style text for the chord of the profile at `index`.
#[must_use]
pub fn profile_chord_label(bindings: &[(Chord, usize)], index: usize) -> Option<String> {
    let (chord, _) = bindings.iter().find(|(_, i)| *i == index)?;
    Some(chord_text(chord))
}

/// "Ctrl+Shift+T"-style text for a chord.
#[must_use]
pub fn chord_text(chord: &Chord) -> String {
    chord_keys(chord).join("+")
}

/// The display names of a chord's keys, in order: `Ctrl`, `Alt`, `Shift`,
/// then the key.
#[must_use]
pub fn chord_keys(chord: &Chord) -> Vec<String> {
    let mut keys: Vec<String> = [
        (chord.ctrl, "Ctrl"),
        (chord.alt, "Alt"),
        (chord.shift, "Shift"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, name)| name.to_owned())
    .collect();
    keys.push(match chord.key.as_str() {
        "plus" => "Plus".to_owned(),
        "minus" => "Minus".to_owned(),
        "pageup" => "PgUp".to_owned(),
        "pagedown" => "PgDn".to_owned(),
        k => {
            let mut c = k.chars();
            c.next()
                .map_or_default(|f| f.to_uppercase().chain(c).collect())
        }
    });
    keys
}
