//! sqlite3 (3.55). Its options have one dash or two, a whole name, and their values in the next arguments.

use super::{Session, is_path};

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
const VALUES: [&str; 14] = [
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
    let (mut only_words, mut unknown, mut commands) = (false, false, false);
    let (mut words, mut found) = (0, false);
    while let Some(arg) = args.next() {
        let Some(name) = arg.strip_prefix('-').filter(|_| !only_words) else {
            // The first argument that can be a database is it. The others are commands to run.
            words += 1;
            if !found && !runs(arg) {
                found = true;
                session.database = file_name(arg).map(str::to_owned);
            } else {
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
            "cmd" => {
                args.next();
                commands = true;
            }
            _ if VALUES.contains(&name) => {
                args.next();
            }
            _ if PAIRS.contains(&name) => {
                args.nth(1);
            }
            _ => unknown = true,
        }
    }
    // Beside a `-cmd`, more words can be the rest of its command, which then lacks its quotes.
    session.unclear |= unknown || commands && words > 1;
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
    let script = [".sql", ".txt", ".clitest"].iter().any(|end| {
        arg.len()
            .checked_sub(end.len())
            .and_then(|at| arg.get(at..))
            .is_some_and(|last| last.eq_ignore_ascii_case(end))
    });
    command || script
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
    let ends_so = || ENDINGS.iter().any(|ending| path.ends_with(ending));
    let plain = is_path(path) && (!path.contains(' ') || ends_so());
    path.rsplit('/')
        .next()
        .filter(|name| plain && !name.is_empty())
}
