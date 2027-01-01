//! sqlcmd for SQL Server: Microsoft's ODBC program and the one in Go (1.11), which takes nearly the same options.

use super::options::{Arg, Args, Opt, Takes, by_name};
use super::{Session, is_name, is_port};

/// The options of both: the ODBC one has only the letters. Go's can take the next argument for a value that the ODBC
/// one has attached.
const OPTIONS: &[Opt] = &[
    Opt(Some('K'), "application-intent", Takes::Value),
    Opt(None, "ascii", Takes::Nothing),
    Opt(None, "authentication-method", Takes::Value),
    Opt(Some('c'), "batch-terminator", Takes::Value),
    Opt(Some('z'), "change-password", Takes::Value),
    Opt(Some('Z'), "change-password-exit", Takes::Value),
    Opt(Some('R'), "client-regional-setting", Takes::Nothing),
    Opt(Some('f'), "code-page", Takes::Value),
    Opt(Some('s'), "column-separator", Takes::Value),
    Opt(Some('D'), "data-source", Takes::Nothing),
    Opt(Some('d'), "database-name", Takes::Value),
    Opt(Some('A'), "dedicated-admin-connection", Takes::Nothing),
    Opt(Some('X'), "disable-cmd-and-warn", Takes::Maybe),
    Opt(Some('x'), "disable-variable-substitution", Takes::Nothing),
    Opt(None, "driver-logging-level", Takes::Value),
    Opt(Some('e'), "echo-input", Takes::Nothing),
    Opt(Some('g'), "enable-column-encryption", Takes::Nothing),
    Opt(Some('I'), "enable-quoted-identifiers", Takes::Nothing),
    Opt(Some('N'), "encrypt-connection", Takes::Maybe),
    Opt(Some('m'), "error-level", Takes::Value),
    Opt(Some('V'), "error-severity-level", Takes::Value),
    Opt(Some('r'), "errors-to-stderr", Takes::Maybe),
    Opt(Some('b'), "exit-on-error", Takes::Nothing),
    Opt(Some('Y'), "fixed-type-width", Takes::Value),
    Opt(Some('h'), "headers", Takes::Value),
    Opt(Some('?'), "help", Takes::Nothing),
    Opt(Some('F'), "host-name-in-certificate", Takes::Value),
    Opt(Some('q'), "initial-query", Takes::Value),
    Opt(Some('i'), "input-file", Takes::Many),
    Opt(Some('L'), "list-servers", Takes::Maybe),
    Opt(Some('l'), "login-timeOut", Takes::Value),
    Opt(Some('M'), "multi-subnet-failover", Takes::Maybe),
    Opt(Some('o'), "output-file", Takes::Value),
    Opt(Some('a'), "packet-size", Takes::Value),
    Opt(Some('P'), "password", Takes::Value),
    Opt(Some('Q'), "query", Takes::Value),
    Opt(Some('t'), "query-timeout", Takes::Value),
    Opt(Some('j'), "raw-errors", Takes::Nothing),
    Opt(Some('k'), "remove-control-characters", Takes::Maybe),
    Opt(Some('w'), "screen-width", Takes::Value),
    Opt(Some('S'), "server", Takes::Value),
    Opt(Some('J'), "server-certificate", Takes::Value),
    Opt(None, "server-name", Takes::Value),
    Opt(Some('p'), "statistics", Takes::Maybe),
    Opt(None, "trace-file", Takes::Value),
    Opt(Some('W'), "trim-spaces", Takes::Nothing),
    Opt(Some('C'), "trust-server-certificate", Takes::Nothing),
    Opt(Some('u'), "unicode-output-file", Takes::Nothing),
    Opt(Some('G'), "use-aad", Takes::Nothing),
    Opt(Some('E'), "use-trusted-connection", Takes::Nothing),
    Opt(Some('U'), "user-name", Takes::Value),
    Opt(Some('y'), "variable-type-width", Takes::Value),
    Opt(Some('v'), "variables", Takes::Many),
    Opt(None, "version", Takes::Nothing),
    Opt(None, "vertical", Takes::Nothing),
    Opt(Some('H'), "workstation-name", Takes::Value),
];

/// The options of Go's `sqlcmd query`.
const QUERY_OPTIONS: &[Opt] = &[
    Opt(Some('d'), "database", Takes::Value),
    Opt(Some('h'), "help", Takes::Nothing),
    Opt(Some('?'), "help", Takes::Nothing),
    Opt(Some('q'), "query", Takes::Value),
    Opt(None, "sqlconfig", Takes::Value),
    Opt(Some('t'), "text", Takes::Value),
    Opt(None, "verbosity", Takes::Value),
    Opt(None, "version", Takes::Nothing),
];

/// What a command line says.
pub(super) fn session(args: &[String]) -> Option<Session> {
    match args.first() {
        Some(command) if command == "query" => return query(&args[1..]),
        // Go's other commands manage servers.
        Some(command) if !command.starts_with('-') => return None,
        _ => {}
    }
    let mut session = Session::default();
    let (mut address, mut data_source) = ("", false);
    for arg in Args::new(OPTIONS, by_name, args) {
        match arg {
            Arg::Option("help" | "version" | "list-servers", _) => return None,
            Arg::Option("query" | "input-file" | "change-password-exit", _) => {
                session.one_shot = true;
            }
            Arg::Option("server", value) => address = value.unwrap_or_default(),
            Arg::Option("database-name", value) => session.set_database(value.unwrap_or_default()),
            Arg::Option("data-source", _) => data_source = true,
            Arg::Option(..) => {}
            // It takes no words, so this is the rest of something.
            Arg::Word(_) | Arg::Unknown => session.unclear = true,
        }
    }
    // With a data source, the server is the name of an entry in the ODBC configuration.
    if !data_source {
        match server(address) {
            Some(host) => session.set_host(host),
            None => session.unclear = true,
        }
    }
    Some(session)
}

/// What the arguments after `sqlcmd query` say. Without a query it is a prompt. Its server is in a configuration file.
fn query(args: &[String]) -> Option<Session> {
    let mut session = Session::default();
    for arg in Args::new(QUERY_OPTIONS, by_name, args) {
        match arg {
            Arg::Option("help" | "version", _) => return None,
            Arg::Option("query" | "text", _) => session.one_shot = true,
            // After an unknown option it can be that one's value.
            Arg::Word(_) => session.one_shot |= !session.unclear,
            Arg::Option("database", value) => session.set_database(value.unwrap_or_default()),
            Arg::Option(..) => {}
            Arg::Unknown => session.unclear = true,
        }
    }
    Some(session)
}

/// The host in `[protocol:]host[\instance][,port]` or in the path of a named pipe. Empty for this machine, and `None`
/// when what follows the host is something else: then the host can be a part of it.
fn server(text: &str) -> Option<&str> {
    let address = match text.split_once(':') {
        Some((protocol, rest))
            if ["tcp", "np", "lpc", "admin"]
                .iter()
                .any(|known| protocol.eq_ignore_ascii_case(known)) =>
        {
            rest
        }
        _ => text,
    };
    let (host, names) = if let Some(path) = address.strip_prefix(r"\\") {
        path.split_once('\\')?
    } else {
        let (name, port) = address.split_once(',').unwrap_or((address, "0"));
        if !is_port(port.trim()) {
            return None;
        }
        name.split_once('\\').unwrap_or((name, ""))
    };
    let clear = names.is_empty() || names.split('\\').all(is_name);
    let local = matches!(host, "." | "(local)");
    clear.then_some(if local { "" } else { host })
}
