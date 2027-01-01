//! Database clients: the server and the database a command line names, and whether it leaves an interactive prompt.
//!
//! Command lines of these clients can hold a password, and one with a mistake in it can have the password where a name
//! belongs. So each client's reader takes out the host and the database and nothing else, it takes them only from a text
//! that has the expected form as a whole, and a name counts only when it is plainly one.

use std::net::IpAddr;
use std::sync::LazyLock;

use regex_automata::hybrid::dfa::DFA;
use regex_automata::{Anchored, Input};

use super::{ForegroundCommand, Place, ProgramFact, ProgramProvider, Prompt};

mod mysql;
mod options;
mod postgres;
mod sqlcmd;
mod sqlite;
#[cfg(test)]
mod tests;

/// Recognises psql, pgcli, mysql and mariadb, both programs called sqlcmd, and sqlite3.
pub struct DatabaseProvider;

/// What a command line says of its session, or `None` when it has none: it only prints something.
type Read = fn(&[String]) -> Option<Session>;

/// The clients, by the name of their process. `mysql` can be a link to `mariadb`; it keeps its own name then. pgcli
/// has this name only until it has connected.
const CLIENTS: [(&str, Read); 6] = [
    ("psql", postgres::psql),
    ("pgcli", postgres::pgcli),
    ("mysql", mysql::session),
    ("mariadb", mysql::session),
    ("sqlcmd", sqlcmd::session),
    ("sqlite3", sqlite::session),
];

impl ProgramProvider for DatabaseProvider {
    fn id(&self) -> &'static str {
        "database"
    }

    fn answers_for(&self, name: &str) -> bool {
        CLIENTS.iter().any(|(client, _)| *client == name)
    }

    fn recognise(&self, command: &ForegroundCommand) -> Option<ProgramFact> {
        let (program, read) = CLIENTS.iter().find(|(name, _)| *name == command.name)?;
        let session = read(command.args_of(program)?);
        let prompt = command.stdin_is_terminal && session.as_ref().is_some_and(|s| !s.one_shot);
        Some(ProgramFact {
            place: Some(session.unwrap_or_default().place(program)),
            prompt: prompt.then_some(Prompt { failure_exit: None }),
        })
    }
}

/// What a command line names. It holds only names that can be shown.
#[derive(Default)]
struct Session {
    host: Option<String>,
    database: Option<String>,
    /// Something is no name, or can't be read, so the names may be something else.
    unclear: bool,
    /// It ends by itself, or reads no commands from a user.
    one_shot: bool,
}

impl Session {
    /// Takes `text` for the host. Empty for this machine.
    fn set_host(&mut self, text: &str) {
        self.unclear |= !text.is_empty() && !is_host(text);
        self.host = (!self.unclear && !text.is_empty()).then(|| text.to_owned());
    }

    /// Takes `text` for the database. Empty for the client's own choice.
    fn set_database(&mut self, text: &str) {
        self.unclear |= !text.is_empty() && !is_name(text);
        self.database = (!self.unclear && !text.is_empty()).then(|| text.to_owned());
    }

    /// The place: what is named, or only the client when any of it is unclear.
    fn place(self, program: &str) -> Place {
        let clear = !self.unclear;
        Place::Database {
            program: program.to_owned(),
            host: self.host.filter(|_| clear),
            database: self.database.filter(|_| clear),
        }
    }
}

/// Whether `text` is plainly a name: letters and digits of any script, and the punctuation that real names have and that
/// separates nothing in a URL, a connection text or SQL. White space isn't among it: what follows it can be a password.
/// Nor does it start with a dash, as `-pPASSWORD` does.
fn is_name(text: &str) -> bool {
    let ascii = |c: char| c.is_ascii_alphanumeric() || "_-.$+".contains(c);
    text.starts_with(|c: char| c.is_alphanumeric() || "_.".contains(c))
        && text.chars().all(|c| !c.is_ascii() || ascii(c))
        && (text.is_ascii() || has_only_letters(text))
}

/// Letters, digits and the marks on them, beside anything in ASCII. Left out are those that can't be seen: what Unicode
/// lets a font ignore, such as fillers and variation selectors, and the three blank ones that it doesn't. The long vowel
/// mark is on the key of `-` on a Japanese keyboard, so after ASCII it is a mistyped dash.
const LETTERS: &str = r"(?x)
    (?: \p{ASCII}
      | [\p{Alphabetic}\p{M}\p{N}--[\p{Default_Ignorable_Code_Point}\x{13441}\x{13442}\x{16FE4}\p{ASCII}ーｰ]] [ーｰ]*
    )+ \z";

/// Whether all of `text` is [`LETTERS`]. `std` has no test for marks.
fn has_only_letters(text: &str) -> bool {
    static MATCHER: LazyLock<Option<DFA>> = LazyLock::new(|| DFA::new(LETTERS).ok());
    MATCHER.as_ref().is_some_and(|letters| {
        let input = Input::new(text).anchored(Anchored::Yes);
        let end = letters.try_search_fwd(&mut letters.create_cache(), &input);
        matches!(end, Ok(Some(_)))
    })
}

/// Whether `text` is plainly a host: a name or an address.
fn is_host(text: &str) -> bool {
    text.parse::<IpAddr>().is_ok() || is_name(text)
}

/// Whether `text` is plainly a path. Its folders and its file can have spaces between the words of their names, and a `-`
/// that stands alone there.
fn is_path(text: &str) -> bool {
    text.split('/')
        .all(|part| part.is_empty() || part.replace(" - ", " ").split(' ').all(is_name))
}

/// Whether `text` reads like an option, also with a dash that a web page or an editor puts in place of `-`. As the value
/// of another option it is a mistake: that one's own value is missing, and what follows, which can be a password, is then
/// no name. A `-` alone and the `-- ` of SQL are values.
fn is_option(text: &str) -> bool {
    let dashed = text.trim_start();
    let name = dashed.trim_start_matches(['-', '\u{2013}', '\u{2014}', '\u{2212}', '\u{30fc}']);
    name.len() < dashed.len() && name.starts_with(char::is_alphanumeric)
}

/// Whether `text` is the number of a port, or empty for the usual one.
fn is_port(text: &str) -> bool {
    text.is_empty() || text.parse::<u16>().is_ok()
}

/// Whether `text` is plainly a user, which can have a domain before a `\` or after an `@`, or empty for the usual one.
fn is_user(text: &str) -> bool {
    text.is_empty() || text.split(['\\', '@']).all(is_name)
}
