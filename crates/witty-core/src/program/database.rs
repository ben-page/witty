//! Database clients: the server and the database a command line names, and whether it leaves an interactive prompt.
//!
//! Command lines of these clients can hold a password. Each client's reader takes out the host and the database and
//! nothing else, and a name with a character that only a misread address would have is no place at all.

use std::net::IpAddr;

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
        let session = read(command.args_of(program)?)?;
        let prompt = command.stdin_is_terminal && !session.one_shot;
        Some(ProgramFact {
            place: session.place(program),
            prompt: prompt.then_some(Prompt { failure_exit: None }),
        })
    }
}

/// What a command line names, as it stands there. It has no `Debug`, because nothing has checked the names yet.
#[derive(Default)]
struct Session {
    host: Option<String>,
    database: Option<String>,
    /// Something can't be read, so the names may be something else.
    unclear: bool,
    /// It ends by itself, or reads no commands from a user.
    one_shot: bool,
}

impl Session {
    /// The place, if all it names can be shown.
    fn place(self, program: &str) -> Option<Place> {
        let named = |name: Option<String>| name.filter(|name| !name.is_empty());
        let (host, database) = (named(self.host), named(self.database));
        let shown = !self.unclear
            && (host.is_some() || database.is_some())
            && host.as_deref().is_none_or(is_host)
            && database.as_deref().is_none_or(is_database);
        shown.then(|| Place::Database {
            program: program.to_owned(),
            host,
            database,
        })
    }
}

/// Whether `text` is a host name, an address, or several names with commas between them, and so no part of a longer
/// connection text.
fn is_host(text: &str) -> bool {
    text.parse::<IpAddr>().is_ok()
        || text
            .chars()
            .all(|c| c.is_alphanumeric() || "-._,".contains(c))
}

/// Whether `text` can be shown as the name of a database: no control character, and none that separates the parts of a
/// URL or a connection text, because a part next to it could be a password.
fn is_database(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() || r"@:/\?&=;%".contains(c))
}
