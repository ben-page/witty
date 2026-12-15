//! The rules for a `[links] editor` template.

use super::split;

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
mod tests;
