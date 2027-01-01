//! sqlite3 (3.55). Its options have one dash or two, a whole name, and their values in the next arguments.

use super::Session;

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
    let mut only_words = false;
    while let Some(arg) = args.next() {
        let Some(name) = arg.strip_prefix('-').filter(|_| !only_words) else {
            // The first argument that can be a database is it. The others are commands to run.
            if session.database.is_none() && !runs(arg) {
                session.unclear |= !arg.starts_with("file:") && arg.contains("://");
                session.database = Some(file_name(arg).to_owned());
            } else {
                // After an unknown option it can be that one's value, or the database.
                session.one_shot |= !session.unclear;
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
                args.next();
            }
            _ if PAIRS.contains(&name) => {
                args.nth(1);
            }
            _ => session.unclear = true,
        }
    }
    Some(session)
}

/// Whether the shell runs `arg` also where a database is expected: a command such as `.tables`, or a script.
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

/// The file's own name in a path or a `file:` URL, whose parameters can hold a key.
fn file_name(arg: &str) -> &str {
    let path = match arg.strip_prefix("file:") {
        Some(url) => url.split(['?', '#']).next().unwrap_or_default(),
        None => arg,
    };
    path.rsplit('/').next().unwrap_or_default()
}
