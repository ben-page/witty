//! sqlite3 (3.55). Its options have one dash or two, a whole name, and their values in the next arguments.

use super::{Session, is_option, is_path};

/// The options without a value (`src/shell.c.in`), but for those that change what [`session`] answers.
const FLAGS: [&str; 43] = [
    "append",
    "ascii",
    "backslash",
    "bail",
    "box",
    "column",
    "csv",
    "deserialize",
    "echo",
    "eqp",
    "eqpfull",
    "exclusive",
    "header",
    "html",
    "ifexists",
    "interactive",
    "json",
    "line",
    "list",
    "markdown",
    "memtrace",
    "multiplex",
    "no-rowid-in-view",
    "no-utf8",
    "nofollow",
    "noheader",
    "noinit",
    "pcachetrace",
    "psql",
    "quote",
    "readonly",
    "safe",
    "scanstats",
    "stats",
    "table",
    "tabs",
    "test-parse",
    "unsafe",
    "unsafe-testing",
    "utf8",
    "v",
    "vfstrace",
    "zip",
];

/// The options with one value.
const VALUES: [&str; 15] = [
    "cmd",
    "cmdline-edit",
    "escape",
    "heap",
    "init",
    "maxsize",
    "mmap",
    "newline",
    "nonce",
    "nullvalue",
    "screenwidth",
    "separator",
    "sorterref",
    "threadsafe",
    "vfs",
];

/// The options with two values.
const PAIRS: [&str; 2] = ["lookaside", "pagecache"];

/// What an sqlite3 command line says.
pub(super) fn session(args: &[String]) -> Option<Session> {
    let mut session = Session::default();
    let mut args = args.iter();
    let (mut only_words, mut unknown) = (false, false);
    // A `-cmd`, and a command of one word in front of the database.
    let (mut commands, mut bare) = (false, false);
    let (mut words, mut found) = (0, false);
    while let Some(arg) = args.next() {
        let Some(name) = arg.strip_prefix('-').filter(|_| !only_words) else {
            // The first argument that can be a database is it. The others are commands to run.
            let command = !found && arg.starts_with('.') && runs(arg) && !arg.contains(' ');
            bare |= command;
            words += usize::from(!command);
            if !found && !runs(arg) {
                found = true;
                session.database = file_name(arg).map(str::to_owned);
            } else {
                // Another database is a word too many: then the one before it can be the rest of something.
                let database = !runs(arg) && ends_in(arg, &ENDINGS) && !arg.contains(' ');
                session.unclear |= database;
                // After an unknown option it can be that one's value, or the database.
                session.one_shot |= !unknown;
            }
            continue;
        };
        let name = name.strip_prefix('-').unwrap_or(name);
        match name {
            "" => only_words = true,
            "help" | "version" | "test-argv" => return None,
            "batch" => session.one_shot = true,
            // Its arguments are scripts.
            "runtests" => (session.one_shot, session.unclear) = (true, true),
            // The rest is for the archive command.
            _ if name.starts_with('A') => {
                session.one_shot = true;
                break;
            }
            _ if FLAGS.contains(&name) => {}
            _ if VALUES.contains(&name) => {
                commands |= name == "cmd";
                session.unclear |= args.next().is_some_and(|value| is_option(value));
            }
            _ if PAIRS.contains(&name) => {
                session.unclear |= args.by_ref().take(2).any(|value| is_option(value));
            }
            _ => unknown = true,
        }
    }
    // Beside a command, more words can be the rest of it, which then lacks its quotes. So can a part of a file's name,
    // after one of a single word.
    let spaced = session
        .database
        .as_ref()
        .is_some_and(|name| name.contains(' '));
    session.unclear |= unknown || (commands || bare) && words > 1 || bare && spaced;
    Some(session)
}

/// Whether the shell may run `arg` also where a database is expected: a command such as `.tables`, or a script. It
/// takes a file with one of these endings for a script only when that exists, holds something and is no database. That
/// can't be seen from here, so a database called so goes without its name.
fn runs(arg: &str) -> bool {
    let word = arg.split([' ', ';']).next().unwrap_or_default();
    let command = word.strip_prefix('.').is_some_and(|name| {
        name.starts_with(|c: char| c.is_ascii_lowercase())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    });
    command || ends_in(arg, &[".sql", ".txt", ".clitest"])
}

/// Whether `arg` has one of the `endings`, in any letter case.
fn ends_in(arg: &str, endings: &[&str]) -> bool {
    endings.iter().any(|ending| {
        arg.len()
            .checked_sub(ending.len())
            .and_then(|at| arg.get(at..))
            .is_some_and(|last| last.eq_ignore_ascii_case(ending))
    })
}

/// How a database's file is usually called.
const ENDINGS: [&str; 4] = [".db", ".db3", ".sqlite", ".sqlite3"];

/// The file's own name in a path or a `file:` URL, whose parameters can hold a key. `None` when the path as a whole isn't
/// plainly one: its last part can then be a key. SQL can look like a path with spaces, but doesn't end like one.
fn file_name(arg: &str) -> Option<&str> {
    let path = match arg.strip_prefix("file:") {
        Some(url) => url.split(['?', '#']).next().unwrap_or_default(),
        None => arg,
    };
    let plain = is_path(path) && (!path.contains(' ') || ends_in(path, &ENDINGS));
    path.rsplit('/')
        .next()
        .filter(|name| plain && !name.is_empty())
}
