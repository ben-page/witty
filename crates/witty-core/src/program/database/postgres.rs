//! psql (PostgreSQL 18) and pgcli (4.8), which take the same names and connection texts.

use super::Session;
use super::options::{Arg, Args, Opt, Takes, by_name};

/// psql's options (`src/bin/psql/startup.c`), and `--cluster` of Debian's wrapper.
const PSQL: &[Opt] = &[
    Opt(Some('a'), "echo-all", Takes::Nothing),
    Opt(Some('A'), "no-align", Takes::Nothing),
    Opt(Some('b'), "echo-errors", Takes::Nothing),
    Opt(Some('c'), "command", Takes::Value),
    Opt(None, "cluster", Takes::Value),
    Opt(None, "csv", Takes::Nothing),
    Opt(Some('d'), "dbname", Takes::Value),
    Opt(Some('e'), "echo-queries", Takes::Nothing),
    Opt(Some('E'), "echo-hidden", Takes::Nothing),
    Opt(Some('f'), "file", Takes::Value),
    Opt(Some('F'), "field-separator", Takes::Value),
    Opt(Some('z'), "field-separator-zero", Takes::Nothing),
    Opt(Some('h'), "host", Takes::Value),
    Opt(Some('H'), "html", Takes::Nothing),
    Opt(Some('?'), "help", Takes::Attached),
    Opt(Some('l'), "list", Takes::Nothing),
    Opt(Some('L'), "log-file", Takes::Value),
    Opt(Some('n'), "no-readline", Takes::Nothing),
    Opt(Some('1'), "single-transaction", Takes::Nothing),
    Opt(Some('o'), "output", Takes::Value),
    Opt(Some('p'), "port", Takes::Value),
    Opt(Some('P'), "pset", Takes::Value),
    Opt(Some('q'), "quiet", Takes::Nothing),
    Opt(Some('R'), "record-separator", Takes::Value),
    Opt(Some('0'), "record-separator-zero", Takes::Nothing),
    Opt(Some('s'), "single-step", Takes::Nothing),
    Opt(Some('S'), "single-line", Takes::Nothing),
    Opt(Some('t'), "tuples-only", Takes::Nothing),
    Opt(Some('T'), "table-attr", Takes::Value),
    Opt(Some('U'), "username", Takes::Value),
    Opt(Some('v'), "set", Takes::Value),
    Opt(None, "variable", Takes::Value),
    Opt(Some('V'), "version", Takes::Nothing),
    Opt(Some('w'), "no-password", Takes::Nothing),
    Opt(Some('W'), "password", Takes::Nothing),
    Opt(Some('x'), "expanded", Takes::Nothing),
    Opt(Some('X'), "no-psqlrc", Takes::Nothing),
];

/// pgcli's options (`pgcli/main.py`).
const PGCLI: &[Opt] = &[
    Opt(None, "application-name", Takes::Value),
    Opt(None, "auto-vertical-output", Takes::Nothing),
    Opt(Some('c'), "command", Takes::Value),
    Opt(Some('d'), "dbname", Takes::Value),
    Opt(Some('D'), "dsn", Takes::Value),
    Opt(Some('f'), "file", Takes::Value),
    Opt(None, "help", Takes::Nothing),
    Opt(Some('h'), "host", Takes::Value),
    Opt(None, "init-command", Takes::Value),
    Opt(None, "less-chatty", Takes::Nothing),
    Opt(Some('l'), "list", Takes::Nothing),
    Opt(None, "list-dsn", Takes::Nothing),
    Opt(None, "log-file", Takes::Value),
    Opt(Some('w'), "no-password", Takes::Nothing),
    Opt(Some('W'), "password", Takes::Nothing),
    Opt(None, "pgclirc", Takes::Value),
    Opt(None, "ping", Takes::Nothing),
    Opt(Some('p'), "port", Takes::Value),
    Opt(None, "prompt", Takes::Value),
    Opt(None, "prompt-dsn", Takes::Value),
    Opt(None, "row-limit", Takes::Value),
    Opt(None, "single-connection", Takes::Nothing),
    Opt(None, "ssh-tunnel", Takes::Value),
    Opt(None, "timeout", Takes::Value),
    Opt(Some('t'), "tuples-only", Takes::Nothing),
    Opt(Some('u'), "user", Takes::Value),
    Opt(Some('U'), "username", Takes::Value),
    Opt(Some('v'), "version", Takes::Nothing),
    Opt(None, "warn", Takes::Value),
    Opt(Some('y'), "yes", Takes::Nothing),
];

/// What a psql command line says.
pub(super) fn psql(args: &[String]) -> Option<Session> {
    session(PSQL, args)
}

/// What a pgcli command line says.
pub(super) fn pgcli(args: &[String]) -> Option<Session> {
    session(PGCLI, args)
}

fn session(table: &'static [Opt], args: &[String]) -> Option<Session> {
    let mut session = Session::default();
    let (mut host, mut dbname, mut user) = (None, None, false);
    let mut words = Vec::new();
    for arg in Args::new(table, by_name, args) {
        match arg {
            Arg::Option("help" | "version" | "list-dsn", _) => return None,
            Arg::Option("command" | "file" | "list" | "ping", _) => session.one_shot = true,
            Arg::Option("host", value) => host = value,
            Arg::Option("dbname", value) => dbname = value,
            Arg::Option("user" | "username", _) => user = true,
            // It names a connection in pgcli's configuration.
            Arg::Option("dsn", _) | Arg::Unknown => session.unclear = true,
            Arg::Option(..) => {}
            Arg::Word(word) => words.push(word),
        }
    }
    // The words are the database and the user that no option gives. One too many is a mistake: it can be a password
    // after `-W`, which takes none, and then the word before or after it isn't the database either.
    session.unclear |= words.len() + usize::from(dbname.is_some()) + usize::from(user) > 2;
    session.host = host.and_then(network_host);
    let Some(text) = dbname.or(words.first().copied()) else {
        return Some(session);
    };
    if let Some(connection) = Connection::read(text) {
        session.database = connection.database;
        if let Some(theirs) = connection.host {
            session.host = network_host(&theirs);
        }
    } else {
        session.unclear = true;
    }
    Some(session)
}

/// `host`, unless it is the folder of a socket on this machine.
fn network_host(host: &str) -> Option<String> {
    (!host.starts_with('/')).then(|| host.to_owned())
}

/// What a database argument names: a database, or a connection of its own.
#[derive(Default)]
struct Connection {
    host: Option<String>,
    database: Option<String>,
}

impl Connection {
    /// Reads `text` as libpq does (`fe-connect.c`). `None` when it is a connection text with a mistake in it.
    fn read(text: &str) -> Option<Self> {
        let url = ["postgresql://", "postgres://"]
            .iter()
            .find_map(|scheme| text.strip_prefix(scheme));
        if let Some(rest) = url {
            return Self::url(rest);
        }
        if text.contains('=') {
            return Self::pairs(text);
        }
        Some(Self {
            host: None,
            database: Some(text.to_owned()),
        })
    }

    /// `[user[:password]@][host[:port],...][/database][?name=value&...]`.
    fn url(text: &str) -> Option<Self> {
        let rest = match text.find(['@', '/']) {
            Some(at) if text[at..].starts_with('@') => {
                if has_parameters(&text[..at]) {
                    return None;
                }
                &text[at + 1..]
            }
            _ => text,
        };
        // A password with an unescaped `@` or `/` ends too early, and its rest would be read as a host or a database.
        // It still has the real `@` after it.
        if rest.contains('@') || rest.contains(char::is_whitespace) {
            return None;
        }
        let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (hosts, database) = address.split_once('/').unwrap_or((address, ""));
        let hosts: Vec<&str> = hosts.split(',').map(without_port).collect::<Option<_>>()?;
        let mut names = Names::default();
        names.set("host", decode(&hosts.join(","))?);
        names.set("dbname", decode(database)?);
        for pair in query.split('&').filter(|pair| !pair.is_empty()) {
            let (name, value) = pair.split_once('=')?;
            if value.contains('=') {
                return None;
            }
            names.set(name, decode(value)?);
        }
        Some(names.connection())
    }

    /// `name=value ...`, where a value with a space is in single quotes and `\` takes the next character as it is.
    fn pairs(text: &str) -> Option<Self> {
        let mut names = Names::default();
        let mut rest = text.trim_start_matches(is_space);
        while !rest.is_empty() {
            let (name, after) = rest.split_once('=')?;
            let name = name.trim_end_matches(is_space);
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                return None;
            }
            let after = after.trim_start_matches(is_space);
            let quoted = after.strip_prefix('\'');
            let mut chars = quoted.unwrap_or(after).chars();
            let mut value = String::new();
            loop {
                match chars.next() {
                    Some('\'') if quoted.is_some() => break,
                    Some(c) if quoted.is_none() && is_space(c) => break,
                    Some('\\') => value.extend(chars.next()),
                    Some(c) => value.push(c),
                    None if quoted.is_some() => return None,
                    None => break,
                }
            }
            names.set(name, value);
            rest = chars.as_str().trim_start_matches(is_space);
        }
        Some(names.connection())
    }
}

/// What C's `isspace` takes for white space. With any other, libpq goes on reading the same value, which can be a
/// password.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t'..='\r')
}

/// Whether `text`, which stands before the first `@` of a URL, is an address with parameters after it rather than a
/// user and a password. The `@` is then part of a parameter, such as a password, and what follows it is no host.
fn has_parameters(text: &str) -> bool {
    text.split_once(['?', '#', '&', ';'])
        .is_some_and(|(address, after)| {
            after.contains('=')
                || address.starts_with('[')
                || address.split(',').all(|host| without_port(host).is_some())
        })
}

/// The parameters of a connection that name its server or its database. Any other is dropped at once.
#[derive(Default)]
struct Names {
    host: Option<String>,
    address: Option<String>,
    database: Option<String>,
}

impl Names {
    fn set(&mut self, name: &str, value: String) {
        let kept = match name {
            "host" => &mut self.host,
            "hostaddr" => &mut self.address,
            "dbname" => &mut self.database,
            _ => return,
        };
        *kept = Some(value).filter(|value| !value.is_empty());
    }

    fn connection(self) -> Connection {
        Connection {
            host: self.host.or(self.address),
            database: self.database,
        }
    }
}

/// The host in `host[:port]` or `[address][:port]`, or `None` when it is neither.
fn without_port(text: &str) -> Option<&str> {
    let (host, port) = match text.strip_prefix('[') {
        Some(rest) => {
            let (host, after) = rest.split_once(']')?;
            (
                host,
                after.strip_prefix(':').or(after.is_empty().then_some("")),
            )
        }
        None => match text.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (text, Some("")),
        },
    };
    let port = port?;
    (port.is_empty() || port.parse::<u16>().is_ok()).then_some(host)
}

/// `text` with its `%XX` read, or `None` when one is broken or the result isn't text.
fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        if byte == b'%' {
            let mut digit = || char::from(rest.next()?).to_digit(16);
            let value = digit()? * 16 + digit()?;
            bytes.push(u8::try_from(value).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok()
}
