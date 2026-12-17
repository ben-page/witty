//! A command line as a list of words, and back: the settings dialog's Shell
//! field shows `shell = [...]` as one line of text.
//!
//! The grammar is `witty_core`'s [`witty_core::split_command_line`], the one
//! that splits `links.editor` templates, so a command field and an editor
//! template read quotes the same way. [`join_command`] is [`split_command`]'s
//! inverse, but split is not join's: `"a  b"` splits to two words and joins
//! back as `"a b"`.

/// Why a command line did not split into words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CommandSplitError {
    /// A quote was opened and never closed, or the line ends in a backslash.
    #[error("An unclosed quote, or a backslash at the end")]
    Unterminated,
}

/// Splits `line` into words with the shell-like grammar of
/// [`witty_core::split_command_line`]. A blank line is no words.
///
/// # Errors
///
/// [`CommandSplitError::Unterminated`] for an unclosed quote or a trailing
/// backslash.
pub fn split_command(line: &str) -> Result<Vec<String>, CommandSplitError> {
    witty_core::split_command_line(line).ok_or(CommandSplitError::Unterminated)
}

/// Joins `words` into one line that [`split_command`] reads back as the same
/// words.
///
/// A word is quoted only when it is empty or holds whitespace, `'`, `"` or
/// `\`. Without a `'` it goes in single quotes; otherwise in double quotes,
/// with `"` and `\` escaped. `$`, `~` and globs stay bare: nothing expands
/// them.
#[must_use]
pub fn join_command(words: &[String]) -> String {
    let mut line = String::new();
    for (i, word) in words.iter().enumerate() {
        if i > 0 {
            line.push(' ');
        }
        push_word(&mut line, word);
    }
    line
}

fn push_word(line: &mut String, word: &str) {
    let needs_quotes = word.is_empty()
        || word
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '\'' | '"' | '\\'));
    if !needs_quotes {
        line.push_str(word);
    } else if !word.contains('\'') {
        line.push('\'');
        line.push_str(word);
        line.push('\'');
    } else {
        line.push('"');
        for c in word.chars() {
            if matches!(c, '"' | '\\') {
                line.push('\\');
            }
            line.push(c);
        }
        line.push('"');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(w: &[&str]) -> Vec<String> {
        w.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn split_reads_quotes_and_backslashes() {
        assert_eq!(
            split_command("a 'b c' \"d e\" f\\ g"),
            Ok(words(&["a", "b c", "d e", "f g"]))
        );
        assert_eq!(split_command("a '' b"), Ok(words(&["a", "", "b"])));
    }

    #[test]
    fn split_of_blank_is_no_words() {
        assert_eq!(split_command(""), Ok(vec![]));
        assert_eq!(split_command(" \t "), Ok(vec![]));
    }

    #[test]
    fn split_refuses_an_unterminated_line() {
        for line in ["vim 'x", "a \"b", "a \\"] {
            assert_eq!(
                split_command(line),
                Err(CommandSplitError::Unterminated),
                "{line}"
            );
        }
    }

    #[test]
    fn the_crate_root_names_the_split_and_its_error() {
        assert_eq!(
            crate::split_command("vim 'x"),
            Err(crate::CommandSplitError::Unterminated)
        );
        assert_eq!(crate::join_command(&words(&["a b"])), "'a b'");
    }

    #[test]
    fn join_leaves_plain_words_bare() {
        assert_eq!(join_command(&words(&["zsh", "-l"])), "zsh -l");
        let plain = ["日本語", "naïve", "🙂", "$HOME", "~", "*.rs", "--a=b"];
        assert_eq!(join_command(&words(&plain)), plain.join(" "));
        assert_eq!(join_command(&[]), "");
    }

    #[test]
    fn join_quotes_words_that_need_it() {
        let cases: [(&str, &str); 7] = [
            ("a b", "'a b'"),
            ("", "''"),
            ("it's", "\"it's\""),
            (r"a\b", r"'a\b'"),
            (r#"say "hi""#, r#"'say "hi"'"#),
            (r#"it's "x"\"#, r#""it's \"x\"\\""#),
            ("a\u{3000}b", "'a\u{3000}b'"),
        ];
        for (word, want) in cases {
            assert_eq!(join_command(&words(&[word])), want, "{word:?}");
        }
    }

    #[test]
    fn join_then_split_round_trips() {
        let cases: [&[&str]; 12] = [
            &[],
            &[""],
            &["", ""],
            &["a\tb", "c\nd"],
            &["\u{a0}"],
            &["'"],
            &["\""],
            &["\\"],
            &["\\\""],
            &["it's \"x\" \\ y"],
            &["/opt/my tools/sh", "-l"],
            &["x", "", "y"],
        ];
        for case in cases {
            let v = words(case);
            assert_eq!(split_command(&join_command(&v)), Ok(v), "{case:?}");
        }
    }
}
