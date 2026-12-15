//! Splitting a command line into words, shell style, without a shell.

/// Splits `s` into words the way a POSIX shell reads quoting, and no more.
///
/// Whitespace separates words. Single quotes keep their contents literally. Inside double quotes a backslash
/// escapes only `"`, `\`, `$` and `` ` ``; any other backslash stays. Outside quotes a backslash escapes the next
/// character. Nothing is expanded: `$`, `~` and globs are ordinary characters. Adjacent quoted and unquoted pieces
/// join into one word, and `''` makes an empty word.
///
/// Returns `None` for an unclosed quote or a trailing lone backslash.
#[must_use]
pub fn split(s: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    // A word is open once any character or quote pair has been seen, so `''` is an empty word.
    let mut open = false;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if open {
                    words.push(std::mem::take(&mut word));
                    open = false;
                }
            }
            '\'' => {
                open = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                open = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            e @ ('"' | '\\' | '$' | '`') => word.push(e),
                            other => {
                                word.push('\\');
                                word.push(other);
                            }
                        },
                        c => word.push(c),
                    }
                }
            }
            '\\' => {
                open = true;
                word.push(chars.next()?);
            }
            c => {
                open = true;
                word.push(c);
            }
        }
    }
    if open {
        words.push(word);
    }
    Some(words)
}

/// Whether `s` is a usable `[links] editor` template: it splits, its first word (the program) holds no
/// `{file}`, `{line}` or `{col}` placeholder (a path from terminal output must never be run), it is not a shell
/// running a command string ([`runs_shell_command`]: output text must never reach a shell command line), and a
/// later word holds `{file}`.
#[must_use]
pub fn editor_template_is_valid(s: &str) -> bool {
    let Some(words) = split(s) else { return false };
    let has = |w: &String, p: &str| w.contains(p);
    let Some((program, rest)) = words.split_first() else {
        return false;
    };
    ["{file}", "{line}", "{col}"]
        .iter()
        .all(|p| !has(program, p))
        && !program.is_empty()
        && !runs_shell_command(&words)
        && rest.iter().any(|w| has(w, "{file}"))
}

/// The shells whose `-c` runs its argument as a command line.
const SHELLS: [&str; 20] = [
    "sh", "bash", "zsh", "fish", "dash", "ksh", "mksh", "csh", "tcsh", "ash", "hush", "yash",
    "oksh", "loksh", "posh", "rbash", "pwsh", "nu", "xonsh", "elvish",
];

/// How many times a word holding whitespace is split again while flattening.
const FLATTEN_DEPTH: usize = 4;

/// `words`, plus the value after the first `=` of each option word, plus each of those split again by [`split`]
/// when it holds whitespace, down to [`FLATTEN_DEPTH`] levels.
fn flatten(words: &[String], depth: usize, out: &mut Vec<String>) {
    for word in words {
        out.push(word.clone());
        let value = word
            .starts_with('-')
            .then(|| word.split_once('='))
            .flatten()
            .map(|(_, v)| v);
        if let Some(v) = value {
            out.push(v.to_owned());
        }
        if depth == 0 {
            continue;
        }
        for candidate in std::iter::once(word.as_str()).chain(value) {
            if candidate.contains(char::is_whitespace)
                && let Some(inner) = split(candidate)
            {
                flatten(&inner, depth - 1, out);
            }
        }
    }
}

/// Whether `word`'s file name, minus a trailing version (`zsh-5.9`, `bash5`), is a known shell.
fn is_shell(word: &str) -> bool {
    let name = word.rsplit('/').next().unwrap_or(word);
    SHELLS.contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-'))
}

/// Whether the command line `words` runs a shell on a command string: a word whose file name is a known shell
/// (`SHELLS`) is followed later by an option holding `c` or `C` (`-c`, `-lc`, `-Command`; any such option is
/// refused, failing closed).
///
/// The shell may stand anywhere, so no wrapper list is kept. It was written against `env` (including `-S` and
/// `--split-string=`, whose value is split again), `busybox`, `nice`, `nohup`, `setsid`, `stdbuf`, `timeout`,
/// `sudo` and `flatpak-spawn`. The false positive kept: `tool --lang sh --color {file}` is refused.
#[must_use]
pub fn runs_shell_command(words: &[String]) -> bool {
    let mut flat = Vec::new();
    flatten(words, FLATTEN_DEPTH, &mut flat);
    flat.iter().enumerate().any(|(i, w)| {
        is_shell(w)
            && flat[i + 1..]
                .iter()
                .any(|o| o.starts_with('-') && o.contains(['c', 'C']))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Option<Vec<String>> {
        split(s)
    }

    #[test]
    fn editor_templates_need_a_plain_program_and_a_file_word() {
        for ok in [
            "nvim +{line} {file}",
            "code -g {file}:{line}:{col}",
            "'my ed' {file}",
        ] {
            assert!(editor_template_is_valid(ok), "{ok:?}");
        }
        for bad in [
            "",
            "  ",
            "vim 'x {file}",
            "{file}",
            "{file} --x",
            "{file}x",
            "{line} {file}",
            "vim",
            "vim {line}",
            "{file} {file}",
        ] {
            assert!(!editor_template_is_valid(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_shell_running_a_command_string_is_no_template() {
        for bad in [
            "sh -c 'nvim {file}'",
            "/bin/bash -c 'nvim +{line} {file}'",
            "bash -lc 'nvim {file}'",
            "zsh -i -c 'x {file}'",
            "fish -c 'x {file}'",
            "dash -c 'x {file}'",
            "ksh -c 'x {file}'",
            "mksh -c 'x {file}'",
            "csh -c 'x {file}'",
            "/usr/bin/tcsh -fc 'x {file}'",
            // Behind a wrapper.
            "env sh -c 'nvim {file}'",
            "env FOO=1 bash -lc 'x {file}'",
            "/usr/bin/env -i sh -c 'x {file}'",
            "busybox sh -c 'x {file}'",
            "busybox ash -c 'x {file}'",
            "nice -n 5 sh -c 'x {file}'",
            "nohup sh -c 'x {file}'",
            "setsid -f sh -c 'x {file}'",
            "stdbuf -oL sh -c 'x {file}'",
            "timeout 5 sh -c 'x {file}'",
            "sudo -u me bash -c 'x {file}'",
            "flatpak-spawn --host sh -c 'x {file}'",
            "env -S \"sh -c 'x {file}'\"",
            "env --split-string=\"sh -c 'x {file}'\"",
            // A trailing version, and shells beyond the POSIX ones.
            "/usr/bin/zsh-5.9 -c 'x {file}'",
            "pwsh -Command 'x {file}'",
            "nu -c 'x {file}'",
            // The false positive kept: fail closed.
            "tool --lang sh --color {file}",
        ] {
            assert!(!editor_template_is_valid(bad), "{bad:?}");
        }
        for ok in [
            // Not a shell: its -c is its own.
            "nvim -c 'set ft=rust' {file}",
            "bash-language-server {file}",
            // A shell with no command string runs the file, as any program may get it.
            "bash {file}",
            "bash-language-server {file}",
            "nvim -c 'set ft=sh' {file}",
            "env FOO=1 nvim {file}",
            "kate -l {line} -c {col} {file}",
        ] {
            assert!(editor_template_is_valid(ok), "{ok:?}");
        }
    }

    #[test]
    fn quotes_and_backslashes() {
        assert_eq!(
            words("a 'b c' d\\ e"),
            Some(vec!["a".into(), "b c".into(), "d e".into()])
        );
    }

    #[test]
    fn an_unclosed_quote_is_none() {
        assert_eq!(words("a 'b"), None);
        assert_eq!(words("a \"b"), None);
    }

    #[test]
    fn a_trailing_backslash_is_none() {
        assert_eq!(words("a \\"), None);
    }

    #[test]
    fn empty_and_blank_are_no_words() {
        assert_eq!(words(""), Some(vec![]));
        assert_eq!(words("  \t "), Some(vec![]));
    }

    #[test]
    fn adjacent_pieces_join() {
        assert_eq!(words("a'b'\"c\""), Some(vec!["abc".into()]));
    }

    #[test]
    fn an_empty_quoted_word_is_a_word() {
        assert_eq!(
            words("a '' b"),
            Some(vec!["a".into(), String::new(), "b".into()])
        );
    }

    #[test]
    fn double_quote_escapes() {
        assert_eq!(
            words(r#""a\"b\\c\$d\`e\n""#),
            Some(vec!["a\"b\\c$d`e\\n".to_owned()])
        );
    }

    #[test]
    fn single_quotes_are_literal() {
        assert_eq!(words(r"'a\b$c'"), Some(vec![r"a\b$c".into()]));
    }

    #[test]
    fn nothing_expands() {
        assert_eq!(
            words("~ $HOME *.rs"),
            Some(vec!["~".into(), "$HOME".into(), "*.rs".into()])
        );
    }
}
