//! The rules for a `[links] editor` template.

use super::split;

/// Why a `[links] editor` template is refused. The `Display` text finishes the sentence "it is refused: …".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateProblem {
    /// A quote is never closed, or a backslash ends the template.
    #[error("it has an unclosed quote, or a backslash at the end")]
    Unterminated,
    /// The template has no words.
    #[error("it names no program")]
    NoProgram,
    /// The program, the first word, holds a placeholder.
    #[error("its program, the first word, can't hold {{file}}, {{line}} or {{col}}")]
    PlaceholderProgram,
    /// A shell word is followed by an option with a `c`.
    #[error(
        "\"{word}\" followed by an option with a \"c\" looks like a shell running a command string, which would \
         read the file's name as code; put the command in a script and give the script {{file}}"
    )]
    RunsShell {
        /// The shell word found.
        word: String,
    },
    /// A variable in a later word could supply a shell option.
    #[error(
        "a variable after \"{word}\" could supply a shell option such as -c and run the file's name as code. \
         Put the command in a script and give the script {{file}}"
    )]
    ShellVariable {
        /// The shell word found.
        word: String,
    },
    /// The words nest too deeply, or flatten to too much text, to check.
    #[error("its quoting is nested too deeply to check")]
    TooNested,
    /// No argument holds `{file}`.
    #[error("it has no {{file}}")]
    NoFile,
    /// A word holds `{file}` but is not a file argument.
    #[error(
        "{{file}} must be an argument of its own ({{file}}, {{file}}:{{line}}:{{col}} or --option={{file}}), \
         not part of \"{word}\", which a program could read as code"
    )]
    FileInsideWord {
        /// The word that holds `{file}`.
        word: String,
    },
}

/// Checks that `s` is a usable `[links] editor` template, and names the first problem if not.
///
/// Checked in this order: it splits ([`split`]); its first word, the program, holds no `{file}`, `{line}` or
/// `{col}` (a path from terminal output must never be run); it is not a shell running a command string (output text
/// must never reach a shell command line); a later word holds `{file}`; and every later word that holds `{file}` is
/// a file argument (`{file}`, `{file}:{line}:{col}`, `--option={file}` or `file://{file}`), so the file's name is
/// never part of a larger string a program may read as code.
///
/// Bound: a program that runs or evaluates a whole argument is not detected. `python -c {file}`, `env -S {file}`
/// and `env --split-string={file}` load, and read the file's name as code.
///
/// # Errors
///
/// The first [`TemplateProblem`] found.
pub fn check_editor_template(s: &str) -> Result<(), TemplateProblem> {
    let words = split(s).ok_or(TemplateProblem::Unterminated)?;
    let Some((program, rest)) = words.split_first() else {
        return Err(TemplateProblem::NoProgram);
    };
    if program.is_empty() {
        return Err(TemplateProblem::NoProgram);
    }
    if ["{file}", "{line}", "{col}"]
        .iter()
        .any(|p| program.contains(p))
    {
        return Err(TemplateProblem::PlaceholderProgram);
    }
    check_no_shell(&words)?;
    if !rest.iter().any(|w| w.contains("{file}")) {
        return Err(TemplateProblem::NoFile);
    }
    match rest
        .iter()
        .find(|w| w.contains("{file}") && !is_file_argument(w))
    {
        Some(word) => Err(TemplateProblem::FileInsideWord { word: word.clone() }),
        None => Ok(()),
    }
}

/// Whether `s` is a usable `[links] editor` template ([`check_editor_template`]).
#[must_use]
pub fn editor_template_is_valid(s: &str) -> bool {
    check_editor_template(s).is_ok()
}

/// Whether `word` is, whole, a file argument:
/// `[("-" | "--") name "="] ["file://"] "{file}" [":{line}" [":{col}"]]`, where `name` starts with a letter or
/// digit and goes on with letters, digits, `_` and `-`.
///
/// Anything before or after that can be code to the program that reads the word, so it is not one: `+e{file}` is
/// the command `:e` for vim. Which characters are special differs by program, so the rule lists the safe forms
/// and refuses the rest.
fn is_file_argument(word: &str) -> bool {
    let rest = match word.strip_prefix('-') {
        Some(flags) => {
            let flags = flags.strip_prefix('-').unwrap_or(flags);
            let name_len = flags
                .char_indices()
                .take_while(|&(i, c)| {
                    c.is_ascii_alphanumeric() || (i > 0 && (c == '_' || c == '-'))
                })
                .count();
            match flags[name_len..].strip_prefix('=') {
                Some(value) if name_len > 0 => value,
                _ => return false,
            }
        }
        None => word,
    };
    let rest = rest.strip_prefix("file://").unwrap_or(rest);
    let Some(rest) = rest.strip_prefix("{file}") else {
        return false;
    };
    let rest = match rest.strip_prefix(":{line}") {
        Some(after_line) => after_line.strip_prefix(":{col}").unwrap_or(after_line),
        None => rest,
    };
    rest.is_empty()
}

/// The shells whose `-c` runs its argument as a command line.
const SHELLS: [&str; 20] = [
    "sh", "bash", "zsh", "fish", "dash", "ksh", "mksh", "csh", "tcsh", "ash", "hush", "yash",
    "oksh", "loksh", "posh", "rbash", "pwsh", "nu", "xonsh", "elvish",
];

/// How many times a word is split again while flattening. A word that a split still changes past this depth refuses
/// the template.
const FLATTEN_DEPTH: usize = 4;

/// How many bytes of words flattening may produce. A template that needs more is refused: each value attached to a
/// short option repeats the rest of its word, and this bounds the work a hostile template can cause.
const FLATTEN_BYTES: usize = 1 << 16;

/// The characters that quote others in a command line.
const QUOTING: [char; 3] = ['\'', '"', '\\'];

/// The words of a template, flattened by [`add`](Self::add).
struct Flat {
    /// Every word found, those inside a larger word after it.
    words: Vec<String>,
    /// Where the last word that [`may_give_a_command_string`] stands in `words`.
    last_option: Option<usize>,
    /// One pair of prefixes per split. The containing word and its parts must not count as two variables.
    expansions: Vec<BeforeExpansion>,
    /// How many more bytes `words` may take.
    budget: usize,
}

/// Indices in [`Flat::words`]. Search only the prefix before the last possible variable option in this split.
struct BeforeExpansion {
    start: usize,
    braced: usize,
    dollar: usize,
}

impl Flat {
    /// Adds `words`, each followed by its candidates: the value after the first `=` of an option word, and each value
    /// [`attached`] to a short option. A candidate that starts with `-` is an option itself and is flattened in turn.
    /// A word or candidate that holds whitespace, a quote or a backslash is split again in each of its [`readings`],
    /// and the parts are flattened in turn. A split that gives back that one word found a lone quote or backslash:
    /// the word is added without its [`QUOTING`] instead, as `env -S` may pair them up (it lets `\'` stand inside
    /// single quotes).
    ///
    /// `of_plus`: the words are the parts of a word that starts with `+`. The first of several is then no option: a
    /// shell that gets such a word whole refuses it for its whitespace, and to `env -S` the first part is a program.
    ///
    /// Returns `None`, and the caller refuses the template, when there is more to flatten past `depth` levels or the
    /// words would pass the budget.
    fn add(&mut self, words: &[String], of_plus: bool, depth: usize) -> Option<()> {
        let start = self.words.len();
        let (mut braced, mut dollar) = (start, start);
        for (i, word) in words.iter().enumerate() {
            if word.contains('$') {
                dollar = self.words.len();
                if word.contains("${") {
                    braced = dollar;
                }
            }
            let plus_head = of_plus && i == 0 && words.len() > 1;
            let value = word
                .starts_with('-')
                .then(|| word.split_once('='))
                .flatten()
                .map(|(_, v)| v);
            let values = || value.into_iter().chain(attached(word));
            self.push(word, !plus_head)?;
            for value in values() {
                self.push(value, true)?;
            }
            self.add_parts(word, depth)?;
            for value in values() {
                if value.starts_with('-') {
                    self.add(&[value.to_owned()], false, depth.checked_sub(1)?)?;
                } else {
                    self.add_parts(value, depth)?;
                }
            }
        }
        if dollar > start {
            self.expansions.push(BeforeExpansion {
                start,
                braced,
                dollar,
            });
        }
        Some(())
    }

    /// Adds the parts `word` splits into, if it holds any.
    fn add_parts(&mut self, word: &str, depth: usize) -> Option<()> {
        for reading in readings(word) {
            if !reading.contains(|c: char| c.is_whitespace() || QUOTING.contains(&c)) {
                continue;
            }
            let parts = split(&reading)
                .unwrap_or_else(|| reading.split_whitespace().map(str::to_owned).collect());
            if parts == [word] {
                self.push(&word.replace(QUOTING, ""), true)?;
            } else {
                self.add(&parts, word.starts_with('+'), depth.checked_sub(1)?)?;
            }
        }
        Some(())
    }

    /// Adds `word` alone. `option`: it may be one.
    fn push(&mut self, word: &str, option: bool) -> Option<()> {
        self.budget = self.budget.checked_sub(word.len())?;
        if option && may_give_a_command_string(word) {
            self.last_option = Some(self.words.len());
        }
        self.words.push(word.to_owned());
        Some(())
    }
}

/// How `word` may read when a program splits it: with `\_`, `env -S`'s argument separator, as a space; and, when it
/// holds `\c`, also with that as a space, since it ends the string of `env -S`. The first reading stays beside the
/// second: to other programs `\c` is a `c`.
fn readings(word: &str) -> impl Iterator<Item = String> {
    let separated = word.replace("\\_", " ");
    let ended = separated
        .contains("\\c")
        .then(|| separated.replace("\\c", " "));
    std::iter::once(separated).chain(ended)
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

/// The file name of `word`: what follows its last `/`.
fn file_name(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// Whether `word`'s file name, minus a trailing version (`zsh-5.9`, `bash5`), is a known shell, or may expand to one:
/// it holds `${` (`env -S '${SHELL} -c …'`), or holds `$` and `env_splits` says the words name `env`, whose `-S`
/// expands a bare `$NAME` (uutils coreutils 0.0.27 through 0.9.0, read in its source). Elsewhere a `$` is plain
/// text, as in `nvim -c 'cd $HOME'`.
///
/// A default value may hold a `/` (`${X:/bin/sh}`), which cuts the `${` off the file name. So a file name that holds
/// `}` counts too when the word holds `${`, and so does a word in which [`an_expansion_ends_a_path`]. A `${` earlier in
/// the path, as in `${HOME}/bin/nvim`, does not.
fn is_shell(word: &str, env_splits: bool) -> bool {
    let name = file_name(word);
    name.contains("${")
        || (name.contains('}') && word.contains("${"))
        || (word.contains("${") && readings(word).any(|w| an_expansion_ends_a_path(&w)))
        || (env_splits && name.contains('$'))
        || SHELLS
            .contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-'))
}

/// Whether `text` holds a `${…}` with no `/` between its `}` and the next whitespace or the end, so the last part of a
/// path comes from it. It is asked of the whole text, because a default value may hold whitespace: splitting
/// `${X:/my dir/bash} -c` gives `dir/bash}`, which no longer shows that it is part of an expansion.
fn an_expansion_ends_a_path(text: &str) -> bool {
    // Read from the right, in one pass: a hostile word may hold thousands of `${`.
    let mut in_last_part = true;
    let mut brace_ends_path = false;
    let mut right = None;
    for c in text.chars().rev() {
        match c {
            '/' => in_last_part = false,
            '}' => brace_ends_path = in_last_part,
            '$' if right == Some('{') && brace_ends_path => return true,
            c if c.is_whitespace() => in_last_part = true,
            _ => {}
        }
        right = Some(c);
    }
    false
}

/// Whether `word` is an option that may give a shell its command string. It starts with `-` and holds `c` or `C`
/// anywhere; or it starts with `+`, the letters and digits right after that hold one (`+c`, `+lc`, and `+1c` for zsh;
/// `{line}` and `{col}` are digits), and it holds no whitespace, which a shell refuses (zsh trims the end, and
/// [`Flat::add`] adds `+c` for `'+c '`). The `+` form is the narrower one, so `sh open.sh +{line}:{col} {file}` loads,
/// and so does vim's `+call cursor({line},{col})` after a word that names a shell.
fn may_give_a_command_string(word: &str) -> bool {
    if word.starts_with('-') {
        return word.contains(['c', 'C']);
    }
    let Some(flags) = word.strip_prefix('+') else {
        return false;
    };
    !flags.contains(char::is_whitespace)
        && flags
            .replace("{line}", "1")
            .replace("{col}", "1")
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .any(|c| matches!(c, 'c' | 'C'))
}

/// Checks that the command line `words` runs no shell on a command string: a word whose file name is a known shell
/// (`SHELLS`), or may expand to one (`${SHELL}`, or `$SHELL` beside `env`; [`is_shell`]), is followed later by an
/// option that may give the command string (`-c`, `-lc`, `-Command`, `+c`; [`may_give_a_command_string`]). Any such
/// option is refused, failing closed.
///
/// The shell may stand anywhere, so no wrapper list is kept. The words are flattened first, so a shell inside
/// another word counts too: a word holding whitespace, a quote or a backslash is split again, as are the value of an
/// `--opt=value` word and a value attached to a short option (`-S'sh -c …'`, `-iS…`), with `\_` and `\c` read as a
/// space and a word whose quotes don't balance split at whitespace. This covers `env -S` and `--split-string=`. A
/// template nested deeper than four splits, or one that flattens past 64 KiB, is refused: the limits fail closed. It
/// was written against `env`, `busybox`, `nice`, `nohup`, `setsid`, `stdbuf`, `timeout`, `sudo` and `flatpak-spawn`.
/// A later variable can also supply an option. Check each split separately so a single expansion cannot be both
/// the shell and its option. A variable editor with variable arguments is refused even if it names an ordinary editor.
fn check_no_shell(words: &[String]) -> Result<(), TemplateProblem> {
    let mut flat = Flat {
        words: Vec::new(),
        last_option: None,
        expansions: Vec::new(),
        budget: FLATTEN_BYTES,
    };
    if flat.add(words, false, FLATTEN_DEPTH).is_none() {
        return Err(TemplateProblem::TooNested);
    }
    if flat.last_option.is_none() && flat.expansions.is_empty() {
        return Ok(());
    }
    let env_splits = flat
        .words
        .iter()
        .any(|w| matches!(file_name(w), "env" | "uu-env"));
    if let Some(last) = flat.last_option
        && let Some(word) = shell_word(&flat.words[..last], env_splits)
    {
        return Err(TemplateProblem::RunsShell { word });
    }
    for prefix in flat.expansions {
        let end = if env_splits {
            prefix.dollar
        } else {
            prefix.braced
        };
        let earlier = &flat.words[prefix.start..end];
        if let Some(word) = shell_word(earlier, env_splits) {
            return Err(TemplateProblem::ShellVariable { word });
        }
        // A default like ${X:/my dir/bash} can straddle parts of a split. Check only the prefix
        // before the possible option, so its own variable cannot make the prefix a shell.
        if earlier.len() > 1 && earlier.iter().any(|w| w.contains("${")) {
            let word = earlier.join(" ");
            if an_expansion_ends_a_path(&word) {
                return Err(TemplateProblem::ShellVariable { word });
            }
        }
    }
    Ok(())
}

fn shell_word(words: &[String], env_splits: bool) -> Option<String> {
    let mut shells = words.iter().filter(|w| is_shell(w, env_splits));
    // Name the first match that is a word of its own; a match holding whitespace is named only when no part is.
    let first = shells.clone().next();
    shells
        .find(|w| !w.contains(char::is_whitespace))
        .or(first)
        .cloned()
}

#[cfg(test)]
mod tests;
