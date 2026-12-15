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

/// How many times a word holding whitespace is split again while flattening. A word that still holds whitespace
/// past this depth refuses the template.
const FLATTEN_DEPTH: usize = 4;

/// How many bytes of words flattening may produce. A template that needs more is refused: each value attached to a
/// short option repeats the rest of its word, and this bounds the work a hostile template can cause.
const FLATTEN_BYTES: usize = 1 << 16;

/// Pushes each of `words` onto `out`, followed by its candidates: the value after the first `=` of an option word,
/// and each value [`attached`] to a short option. A word or candidate that holds whitespace, once `\_` reads as a
/// space (`env -S`'s argument separator), is split again by [`split`] (by whitespace alone when its quotes don't
/// balance) and flattened in turn, down to [`FLATTEN_DEPTH`] levels.
///
/// Returns `None`, and the caller refuses the template, when a word still holds whitespace past that depth or the
/// words pushed would pass `budget` bytes.
fn flatten(
    words: &[String],
    depth: usize,
    out: &mut Vec<String>,
    budget: &mut usize,
) -> Option<()> {
    for word in words {
        let value = word
            .starts_with('-')
            .then(|| word.split_once('='))
            .flatten()
            .map(|(_, v)| v);
        let candidates = || {
            std::iter::once(word.as_str())
                .chain(value)
                .chain(attached(word))
        };
        for candidate in candidates() {
            *budget = budget.checked_sub(candidate.len())?;
            out.push(candidate.to_owned());
        }
        for candidate in candidates() {
            let candidate = candidate.replace("\\_", " ");
            if !candidate.contains(char::is_whitespace) {
                continue;
            }
            let inner = split(&candidate)
                .unwrap_or_else(|| candidate.split_whitespace().map(str::to_owned).collect());
            flatten(&inner, depth.checked_sub(1)?, out, budget)?;
        }
    }
    Some(())
}

/// For a short-option word (`-iSsh`: one `-`), the rest of the word after each letter of its leading run of ASCII
/// letters (`Ssh`, `sh`, `h`): a value attached to a short option, as `env -S'sh -c …'` gives.
fn attached(word: &str) -> impl Iterator<Item = &str> {
    let letters = word
        .strip_prefix('-')
        .filter(|rest| !rest.starts_with('-'))
        .map_or(0, |rest| {
            rest.bytes().take_while(u8::is_ascii_alphabetic).count()
        });
    (2..=letters + 1)
        .map(move |i| &word[i..])
        .filter(|rest| !rest.is_empty())
}

/// Whether `word`'s file name, minus a trailing version (`zsh-5.9`, `bash5`), is a known shell, or may expand to one
/// (it starts with `$` or holds `${`, as `env -S '${SHELL} -c …'` expands it).
fn is_shell(word: &str) -> bool {
    let name = word.rsplit('/').next().unwrap_or(word);
    name.starts_with('$')
        || name.contains("${")
        || SHELLS
            .contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-'))
}

/// Whether the command line `words` runs a shell on a command string: a word whose file name is a known shell
/// (`SHELLS`), or may expand to one (`$SHELL`, `${SHELL}`), is followed later by an option holding `c` or `C` (`-c`,
/// `-lc`, `-Command`; any such option is refused, failing closed).
///
/// The shell may stand anywhere, so no wrapper list is kept. The words are flattened first, so a shell inside
/// another word counts too: a word holding whitespace is split again, as are the value of an `--opt=value` word and
/// a value attached to a short option (`-S'sh -c …'`, `-iS…`), with `\_` read as a space and a word whose quotes
/// don't balance split at whitespace. This covers `env -S` and `--split-string=`. A template nested deeper than
/// four splits, or one that flattens past 64 KiB, is refused: the limits fail closed. It was written against
/// `env`, `busybox`, `nice`, `nohup`, `setsid`, `stdbuf`, `timeout`, `sudo` and `flatpak-spawn`. The false positive
/// kept: `tool --lang sh --color {file}` is refused.
#[must_use]
pub fn runs_shell_command(words: &[String]) -> bool {
    let mut flat = Vec::new();
    let mut budget = FLATTEN_BYTES;
    if flatten(words, FLATTEN_DEPTH, &mut flat, &mut budget).is_none() {
        return true;
    }
    let last_option_with_c = flat
        .iter()
        .rposition(|o| o.starts_with('-') && o.contains(['c', 'C']));
    last_option_with_c.is_some_and(|last| flat[..last].iter().any(|w| is_shell(w)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Option<Vec<String>> {
        split(s)
    }

    /// `sh -c 'x {file}'` wrapped in `env -S '…'` `levels` times, each level quoted for the one outside it.
    fn nested_env(levels: usize) -> String {
        let mut template = "sh -c 'x {file}'".to_owned();
        for _ in 0..levels {
            template = format!("env -S '{}'", template.replace('\'', r"'\''"));
        }
        template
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
            // `env -S` forms that POSIX quoting alone doesn't show: a value attached to a short option,
            // `${VAR}`, `\_` as a separator, and `\'` inside single quotes (an unsplittable word).
            "env -S'sh -c \"nvim {file}\"'",
            "env -iS'sh -c \"x {file}\"'",
            "env -S '${SHELL} -c \"nvim {file}\"'",
            "env -S 'sh\\_-c\\_\"nvim {file}\"'",
            r#"env -S "sh -c 'echo \'x {file}'""#,
            // Nested past the depth limit: refused, not waved through.
            &nested_env(FLATTEN_DEPTH + 1),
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
            // A `-c` before the shell word is not its command string.
            "kate -c {col} --syntax bash {file}",
            "nvim -c 'set ft=sh' {file}",
            "env FOO=1 nvim {file}",
            "kate -l {line} -c {col} {file}",
        ] {
            assert!(editor_template_is_valid(ok), "{ok:?}");
        }
    }

    #[test]
    fn a_template_that_flattens_too_far_is_refused() {
        // Each letter of a short option's run repeats the rest of the word as a candidate: 400 letters flatten to
        // some 80 KB, past the budget, so the template is refused rather than searched.
        let long = format!("nvim {{file}} -{}", "a".repeat(400));
        assert!(!editor_template_is_valid(&long));
        // A long template people write is far inside it.
        let long_ok = format!("nvim -c '{}' {{file}}", "set ft=rust ".repeat(100));
        assert!(editor_template_is_valid(&long_ok));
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
