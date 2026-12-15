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
/// a file argument (`{file}`, `{file}:{line}:{col}`, `--option={file}` or `file://{file}`), so no program can read
/// the file's name as code.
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
/// `}` counts too when the word holds `${`. A `${` earlier in the word, as in `${HOME}/bin/nvim`, does not.
fn is_shell(word: &str, env_splits: bool) -> bool {
    let name = file_name(word);
    name.contains("${")
        || (name.contains('}') && word.contains("${"))
        || (env_splits && name.contains('$'))
        || SHELLS
            .contains(&name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-'))
}

/// Checks that the command line `words` runs no shell on a command string: a word whose file name is a known shell
/// (`SHELLS`), or may expand to one (`${SHELL}`, or `$SHELL` beside `env`), is followed later by an option holding
/// `c` or `C` (`-c`, `-lc`, `-Command`; any such option is refused, failing closed).
///
/// The shell may stand anywhere, so no wrapper list is kept. The words are flattened first, so a shell inside
/// another word counts too: a word holding whitespace is split again, as are the value of an `--opt=value` word and
/// a value attached to a short option (`-S'sh -c …'`, `-iS…`), with `\_` read as a space and a word whose quotes
/// don't balance split at whitespace. This covers `env -S` and `--split-string=`. A template nested deeper than
/// four splits, or one that flattens past 64 KiB, is refused: the limits fail closed. It was written against
/// `env`, `busybox`, `nice`, `nohup`, `setsid`, `stdbuf`, `timeout`, `sudo` and `flatpak-spawn`. The false positive
/// kept: `tool --lang sh --color {file}` is refused.
fn check_no_shell(words: &[String]) -> Result<(), TemplateProblem> {
    let mut flat = Vec::new();
    let mut budget = FLATTEN_BYTES;
    if flatten(words, FLATTEN_DEPTH, &mut flat, &mut budget).is_none() {
        return Err(TemplateProblem::TooNested);
    }
    let env_splits = flat
        .iter()
        .any(|w| matches!(file_name(w), "env" | "uu-env"));
    let last_option_with_c = flat
        .iter()
        .rposition(|o| o.starts_with('-') && o.contains(['c', 'C']));
    let Some(last) = last_option_with_c else {
        return Ok(());
    };
    let mut shells = flat[..last].iter().filter(|w| is_shell(w, env_splits));
    // Name the first match that is a word of its own; a match holding whitespace is named only when no part is.
    let first = shells.clone().next();
    let named = shells.find(|w| !w.contains(char::is_whitespace)).or(first);
    named.map_or(Ok(()), |word| {
        Err(TemplateProblem::RunsShell { word: word.clone() })
    })
}

#[cfg(test)]
mod tests;
