//! The text of the dialog's text fields. Pure.

use std::collections::HashMap;

use witty_config::{Entry, Kind, SettingValue, entries, join_command, split_command};

/// The text a field holds while the user types, and the problem with it.
///
/// The text is kept as typed: the value reaches the draft only when it parses
/// and passes the loader's check, so a half-typed `'` is not dropped and
/// `zsh "a b"` is not re-quoted under the cursor.
pub(crate) struct FieldText {
    text: String,
    problem: Option<String>,
    /// The value the text was made from or last produced.
    stands_for: SettingValue,
}

impl FieldText {
    /// A field showing `text`, which stands for `shown_for`.
    pub(crate) fn new(text: String, shown_for: SettingValue) -> Self {
        Self {
            text,
            problem: None,
            stands_for: shown_for,
        }
    }

    /// The text as typed.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Why the text is not a value, if it is not.
    pub(crate) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Follows a change of `value` made elsewhere (a reload, a reset): when it
    /// differs from the value the text stands for and the text has no problem,
    /// the text becomes `show(value)`. A text with a problem is kept.
    pub(crate) fn follow(
        &mut self,
        value: &SettingValue,
        show: impl FnOnce(&SettingValue) -> String,
    ) {
        if *value != self.stands_for && self.problem.is_none() {
            self.text = show(value);
            self.stands_for = value.clone();
        }
    }

    /// Takes the typed `text`, keeping it. `parse` turns it into a value: `Ok`
    /// clears the problem and returns the value; `Err` keeps its message as
    /// the problem and returns `None`.
    pub(crate) fn edit(
        &mut self,
        text: String,
        parse: impl FnOnce(&str) -> Result<SettingValue, String>,
    ) -> Option<SettingValue> {
        self.text = text;
        match parse(&self.text) {
            Ok(value) => {
                self.problem = None;
                self.stands_for = value.clone();
                Some(value)
            }
            Err(message) => {
                self.problem = Some(message);
                None
            }
        }
    }

    /// Checks the text again, for a value `parse` may now accept: it is
    /// [`Self::edit`] of the field's own text while there is a problem, so a
    /// text still refused gets the newer message. `None`, and no change, with
    /// no problem.
    pub(crate) fn recheck(
        &mut self,
        parse: impl FnOnce(&str) -> Result<SettingValue, String>,
    ) -> Option<SettingValue> {
        self.problem.as_ref()?;
        let text = self.text.clone();
        self.edit(text, parse)
    }
}

/// The text fields of the dialog, by entry key.
#[derive(Default)]
pub(crate) struct FieldTexts {
    fields: HashMap<&'static str, FieldText>,
}

impl FieldTexts {
    /// The field for `e`, made from [`entry_text`] of `value` on first use and
    /// following `value` afterwards.
    pub(crate) fn field(&mut self, e: &'static Entry, value: &SettingValue) -> &mut FieldText {
        let f = self
            .fields
            .entry(e.key)
            .or_insert_with(|| FieldText::new(entry_text(e, value), value.clone()));
        f.follow(value, |v| entry_text(e, v));
        f
    }

    /// The problem with `e`'s field, if it has one.
    pub(crate) fn problem(&self, e: &Entry) -> Option<&str> {
        self.fields.get(e.key).and_then(FieldText::problem)
    }

    /// The first entry, in catalogue order, whose field has a problem.
    pub(crate) fn first_problem(&self) -> Option<&'static Entry> {
        entries().iter().find(|e| {
            self.fields
                .get(e.key)
                .is_some_and(|f| f.problem().is_some())
        })
    }
}

/// Whether entries of `kind` are edited in a [`FieldText`]: a command, a pattern or
/// feature list, or an editor template, whose text is kept as typed.
pub(crate) fn has_field_text(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Patterns | Kind::Features { .. } | Kind::Command { .. } | Kind::EditorTemplate
    )
}

/// The text that shows `v` for `e`: a command's words joined and quoted, an
/// editor template with `"auto"` as blank, any other string as it is. A
/// value of the wrong shape for `e` (a string for a command, a list for
/// anything else) is a bug: it asserts in a debug build and shows as blank
/// otherwise.
pub(crate) fn entry_text(e: &Entry, v: &SettingValue) -> String {
    let fits = match e.kind {
        Kind::Patterns | Kind::Features { .. } | Kind::Command { .. } => {
            matches!(v, SettingValue::List(_))
        }
        _ => matches!(v, SettingValue::Str(_)),
    };
    debug_assert!(
        fits,
        "{}: {v:?} is not a value of its kind, {:?}",
        e.key, e.kind
    );
    if !fits {
        return String::new();
    }
    match (e.kind, v) {
        (
            Kind::Patterns | Kind::Features { .. } | Kind::Command { .. },
            SettingValue::List(words),
        ) => join_command(words),
        (Kind::EditorTemplate, SettingValue::Str(s)) if s == "auto" => String::new(),
        (_, SettingValue::Str(s)) => s.clone(),
        _ => String::new(),
    }
}

/// The value `text` stands for in `e`, or the message saying why it is none.
/// A command is split into words; an editor template is trimmed, with blank or
/// `"auto"` meaning automatic. Both are then checked as the loader would. Any
/// other kind passes the plain string to the check.
pub(crate) fn parse_entry_text(e: &Entry, text: &str) -> Result<SettingValue, String> {
    let value = match e.kind {
        Kind::Patterns | Kind::Features { .. } | Kind::Command { .. } => {
            SettingValue::List(split_command(text).map_err(|err| err.to_string())?)
        }
        Kind::EditorTemplate => {
            let t = text.trim();
            SettingValue::Str(if t.is_empty() { "auto" } else { t }.to_owned())
        }
        _ => SettingValue::Str(text.to_owned()),
    };
    e.check(&value)?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_config::{SettingValue, entry};

    fn list(words: &[&str]) -> SettingValue {
        SettingValue::List(words.iter().map(|w| (*w).to_owned()).collect())
    }

    #[test]
    fn patterns_preserve_regex_backslashes_and_spaces() {
        let e = entry("selection.quick_select_patterns").unwrap();
        let values = list(&[r"INC-\d+", r"TASK [0-9]+"]);
        assert_eq!(
            parse_entry_text(e, r"'INC-\d+' 'TASK [0-9]+'").unwrap(),
            values
        );
        assert_eq!(
            parse_entry_text(e, &entry_text(e, &values)).unwrap(),
            values
        );
        assert!(parse_entry_text(e, "'a*'").is_err());
    }

    #[test]
    fn features_are_words_and_a_half_typed_one_is_a_problem() {
        let e = entry("font.features").unwrap();
        let values = list(&["cv01=2", "-ss03"]);
        assert_eq!(parse_entry_text(e, " cv01=2  -ss03 ").unwrap(), values);
        assert_eq!(entry_text(e, &values), "cv01=2 -ss03");
        assert!(parse_entry_text(e, "cv01=").is_err());
        assert_eq!(parse_entry_text(e, "").unwrap(), list(&[]));
    }

    fn shell() -> &'static witty_config::Entry {
        entry("shell").unwrap()
    }

    fn editor() -> &'static witty_config::Entry {
        entry("links.editor").unwrap()
    }

    fn shell_field(text: &str) -> FieldText {
        FieldText::new(text.to_owned(), list(&[]))
    }

    #[test]
    fn a_new_field_shows_the_value() {
        assert_eq!(
            entry_text(shell(), &list(&["/opt/my tools/sh", "-l"])),
            "'/opt/my tools/sh' -l"
        );
        assert_eq!(entry_text(editor(), &SettingValue::Str("auto".into())), "");
        assert_eq!(
            entry_text(editor(), &SettingValue::Str("nvim {file}".into())),
            "nvim {file}"
        );
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "is not a value of its kind")]
    fn a_value_of_the_wrong_shape_is_a_bug() {
        entry_text(shell(), &SettingValue::Str("zsh".into()));
    }

    #[test]
    fn a_valid_edit_gives_the_value_and_keeps_the_text() {
        let mut f = shell_field("");
        let got = f.edit("zsh  -l".into(), |t| parse_entry_text(shell(), t));
        assert_eq!(got, Some(list(&["zsh", "-l"])));
        f.follow(&list(&["zsh", "-l"]), |v| entry_text(shell(), v));
        assert_eq!(f.text(), "zsh  -l");
        assert_eq!(f.problem(), None);
    }

    #[test]
    fn an_invalid_edit_gives_nothing_and_keeps_the_problem() {
        let mut f = shell_field("");
        assert_eq!(
            f.edit("zsh 'x".into(), |t| parse_entry_text(shell(), t)),
            None
        );
        assert_eq!(
            f.problem(),
            Some("An unclosed quote, or a backslash at the end")
        );
        assert_eq!(f.text(), "zsh 'x");
        assert_eq!(f.edit("''".into(), |t| parse_entry_text(shell(), t)), None);
        assert!(f.problem().unwrap().contains("shell must name a program"));
        let mut g = FieldText::new(String::new(), SettingValue::Str("auto".into()));
        assert_eq!(
            g.edit("nvim".into(), |t| parse_entry_text(editor(), t)),
            None
        );
        assert!(g.problem().unwrap().contains("links.editor"));
    }

    #[test]
    fn a_value_changed_elsewhere_replaces_a_valid_text() {
        let mut f = FieldText::new("zsh".into(), list(&["zsh"]));
        f.follow(&list(&["fish"]), |v| entry_text(shell(), v));
        assert_eq!(f.text(), "fish");
        assert_eq!(f.problem(), None);
    }

    #[test]
    fn a_text_with_a_problem_survives_a_value_change() {
        let mut f = FieldText::new("zsh".into(), list(&["zsh"]));
        assert_eq!(
            f.edit("zsh 'x".into(), |t| parse_entry_text(shell(), t)),
            None
        );
        f.follow(&list(&["fish"]), |v| entry_text(shell(), v));
        assert_eq!(f.text(), "zsh 'x");
        assert!(f.problem().is_some());
    }

    #[test]
    fn a_fixed_text_follows_the_value_again() {
        let mut f = FieldText::new("zsh".into(), list(&["zsh"]));
        assert_eq!(
            f.edit("zsh 'x".into(), |t| parse_entry_text(shell(), t)),
            None
        );
        f.follow(&list(&["fish"]), |v| entry_text(shell(), v));
        assert_eq!(f.text(), "zsh 'x", "kept while it has a problem");
        assert_eq!(
            f.edit("zsh 'x'".into(), |t| parse_entry_text(shell(), t)),
            Some(list(&["zsh", "x"]))
        );
        assert_eq!(f.problem(), None);
        f.follow(&list(&["nu"]), |v| entry_text(shell(), v));
        assert_eq!(f.text(), "nu", "a reload replaces it again");
    }

    #[test]
    fn blank_and_auto_are_automatic() {
        for t in ["", "auto", "  auto  "] {
            assert_eq!(
                parse_entry_text(editor(), t),
                Ok(SettingValue::Str("auto".into())),
                "{t:?}"
            );
        }
    }

    #[test]
    fn blank_shell_is_the_login_shell() {
        assert_eq!(parse_entry_text(shell(), "   "), Ok(list(&[])));
    }

    #[test]
    fn first_problem_names_the_field() {
        let mut fields = FieldTexts::default();
        assert!(fields.first_problem().is_none());
        fields.field(shell(), &list(&[]));
        let ed = fields.field(editor(), &SettingValue::Str("auto".into()));
        assert_eq!(
            ed.edit("nvim".into(), |t| parse_entry_text(editor(), t)),
            None
        );
        assert_eq!(fields.first_problem().map(|e| e.key), Some("links.editor"));
        let sh = fields.field(shell(), &list(&[]));
        assert_eq!(sh.edit("'".into(), |t| parse_entry_text(shell(), t)), None);
        assert_eq!(fields.first_problem().map(|e| e.key), Some("shell"));
    }
}
