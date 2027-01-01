//! The `mysql` client of MySQL (26.10) and the `mariadb` one (15.2), which is also called `mysql`.

use super::options::{Arg, Args, Opt, Takes, by_name};
use super::{Session, is_option, is_path, is_port, is_user};

/// The options of both (`client/mysql.cc`), and those read before them (`mysys/my_default`).
const OPTIONS: &[Opt] = &[
    Opt(None, "abort-source-on-error", Takes::Nothing),
    Opt(
        None,
        "authentication-oci-client-config-profile",
        Takes::Value,
    ),
    Opt(
        None,
        "authentication-openid-connect-client-id-token-file",
        Takes::Value,
    ),
    Opt(None, "auto-rehash", Takes::Nothing),
    Opt(None, "auto-vertical-output", Takes::Nothing),
    Opt(Some('B'), "batch", Takes::Nothing),
    Opt(None, "binary-as-hex", Takes::Nothing),
    Opt(None, "binary-mode", Takes::Nothing),
    Opt(None, "bind-address", Takes::Value),
    Opt(None, "build-completion-hash", Takes::Nothing),
    Opt(None, "character-sets-dir", Takes::Value),
    Opt(None, "column-names", Takes::Nothing),
    Opt(None, "column-type-info", Takes::Nothing),
    Opt(None, "commands", Takes::Nothing),
    Opt(Some('c'), "comments", Takes::Nothing),
    Opt(Some('C'), "compress", Takes::Nothing),
    Opt(None, "compression-algorithms", Takes::Value),
    Opt(None, "connect-expired-password", Takes::Nothing),
    Opt(None, "connect-timeout", Takes::Value),
    Opt(Some('D'), "database", Takes::Value),
    Opt(Some('#'), "debug", Takes::Attached),
    Opt(None, "debug-check", Takes::Nothing),
    Opt(Some('T'), "debug-info", Takes::Nothing),
    Opt(None, "default-auth", Takes::Value),
    Opt(None, "default-character-set", Takes::Value),
    Opt(None, "defaults-extra-file", Takes::Value),
    Opt(None, "defaults-file", Takes::Value),
    Opt(None, "defaults-group-suffix", Takes::Value),
    Opt(None, "delimiter", Takes::Value),
    Opt(None, "dns-srv-name", Takes::Value),
    Opt(None, "enable-cleartext-plugin", Takes::Nothing),
    Opt(Some('e'), "execute", Takes::Value),
    Opt(Some('f'), "force", Takes::Nothing),
    Opt(None, "force-pqc", Takes::Attached),
    Opt(None, "get-server-public-key", Takes::Nothing),
    Opt(Some('?'), "help", Takes::Nothing),
    Opt(Some('I'), "help", Takes::Nothing),
    Opt(None, "histignore", Takes::Value),
    Opt(Some('h'), "host", Takes::Value),
    Opt(Some('H'), "html", Takes::Nothing),
    Opt(Some('U'), "i-am-a-dummy", Takes::Nothing),
    Opt(Some('i'), "ignore-spaces", Takes::Nothing),
    Opt(None, "init-command", Takes::Value),
    Opt(None, "init-command-add", Takes::Value),
    Opt(None, "line-numbers", Takes::Nothing),
    Opt(None, "load-data-local-dir", Takes::Value),
    Opt(None, "local-infile", Takes::Attached),
    Opt(None, "login-path", Takes::Value),
    Opt(None, "max-allowed-packet", Takes::Value),
    Opt(None, "max-join-size", Takes::Value),
    Opt(Some('G'), "named-commands", Takes::Nothing),
    Opt(None, "net-buffer-length", Takes::Value),
    Opt(None, "network-namespace", Takes::Value),
    Opt(Some('A'), "no-auto-rehash", Takes::Nothing),
    Opt(Some('b'), "no-beep", Takes::Nothing),
    Opt(None, "no-defaults", Takes::Nothing),
    Opt(None, "no-login-paths", Takes::Nothing),
    Opt(None, "oci-config-file", Takes::Value),
    Opt(Some('o'), "one-database", Takes::Nothing),
    Opt(None, "pager", Takes::Attached),
    Opt(Some('p'), "password", Takes::Attached),
    Opt(None, "password1", Takes::Attached),
    Opt(None, "password2", Takes::Attached),
    Opt(None, "password3", Takes::Attached),
    Opt(Some('W'), "pipe", Takes::Nothing),
    Opt(
        None,
        "plugin-authentication-kerberos-client-mode",
        Takes::Value,
    ),
    Opt(
        None,
        "plugin-authentication-webauthn-client-preserve-privacy",
        Takes::Nothing,
    ),
    Opt(None, "plugin-authentication-webauthn-device", Takes::Value),
    Opt(None, "plugin-dir", Takes::Value),
    Opt(Some('P'), "port", Takes::Value),
    Opt(None, "print-defaults", Takes::Nothing),
    Opt(None, "print-query-on-error", Takes::Nothing),
    Opt(None, "progress-reports", Takes::Nothing),
    Opt(None, "prompt", Takes::Value),
    Opt(None, "protocol", Takes::Value),
    Opt(Some('q'), "quick", Takes::Nothing),
    Opt(None, "quick-max-column-width", Takes::Value),
    Opt(Some('r'), "raw", Takes::Nothing),
    Opt(None, "reconnect", Takes::Nothing),
    Opt(None, "register-factor", Takes::Value),
    Opt(Some('U'), "safe-updates", Takes::Nothing),
    Opt(None, "sandbox", Takes::Nothing),
    Opt(None, "script-dir", Takes::Value),
    Opt(None, "secure-auth", Takes::Nothing),
    Opt(None, "select-limit", Takes::Value),
    Opt(None, "server-arg", Takes::Value),
    Opt(None, "server-public-key-path", Takes::Value),
    Opt(None, "shared-memory-base-name", Takes::Value),
    Opt(None, "show-query-costs", Takes::Nothing),
    Opt(None, "show-warnings", Takes::Nothing),
    Opt(None, "sigint-ignore", Takes::Nothing),
    Opt(Some('s'), "silent", Takes::Nothing),
    Opt(Some('N'), "skip-column-names", Takes::Nothing),
    Opt(Some('L'), "skip-line-numbers", Takes::Nothing),
    Opt(Some('S'), "socket", Takes::Value),
    Opt(None, "ssl", Takes::Attached),
    Opt(None, "ssl-ca", Takes::Value),
    Opt(None, "ssl-capath", Takes::Value),
    Opt(None, "ssl-cert", Takes::Value),
    Opt(None, "ssl-cipher", Takes::Value),
    Opt(None, "ssl-crl", Takes::Value),
    Opt(None, "ssl-crlpath", Takes::Value),
    Opt(None, "ssl-fips-mode", Takes::Value),
    Opt(None, "ssl-fp", Takes::Value),
    Opt(None, "ssl-fplist", Takes::Value),
    Opt(None, "ssl-key", Takes::Value),
    Opt(None, "ssl-mode", Takes::Value),
    Opt(None, "ssl-session-data", Takes::Value),
    Opt(
        None,
        "ssl-session-data-continue-on-failed-reuse",
        Takes::Attached,
    ),
    Opt(None, "ssl-verify-server-cert", Takes::Attached),
    Opt(Some('j'), "syslog", Takes::Nothing),
    Opt(None, "system-command", Takes::Nothing),
    Opt(Some('t'), "table", Takes::Nothing),
    Opt(None, "tee", Takes::Value),
    Opt(None, "telemetry-client", Takes::Nothing),
    Opt(None, "tls-ciphersuites", Takes::Value),
    Opt(None, "tls-kex", Takes::Value),
    Opt(None, "tls-sni-servername", Takes::Value),
    Opt(None, "tls-version", Takes::Value),
    Opt(Some('n'), "unbuffered", Takes::Nothing),
    Opt(None, "use-pqc-sign", Takes::Attached),
    Opt(Some('u'), "user", Takes::Value),
    Opt(Some('v'), "verbose", Takes::Nothing),
    Opt(Some('V'), "version", Takes::Nothing),
    Opt(Some('E'), "vertical", Takes::Nothing),
    Opt(Some('w'), "wait", Takes::Nothing),
    Opt(Some('X'), "xml", Takes::Nothing),
    Opt(None, "zstd-compression-level", Takes::Value),
];

/// What an option is called here that a prefix switches on or off, or that may be unknown.
const SWITCHED: &str = "switched";

/// What is left of `-password`, `-passwd`, `-pass`, `-pwd` and `-pw` after the `-p` that the client reads there.
const AFTER_P: [&str; 5] = ["assword", "asswd", "ass", "wd", "w"];

/// What a command line says.
pub(super) fn session(args: &[String]) -> Option<Session> {
    let mut session = Session::default();
    let (mut words, mut by_option, mut blank) = (0, false, false);
    // The argument before this one is a password that the client has overwritten.
    let mut erased = false;
    for arg in Args::new(OPTIONS, find, args) {
        let after_erased = std::mem::take(&mut erased);
        if let Arg::Option(name, Some(value)) = arg {
            session.unclear |= !name.starts_with("password") && is_option(value);
        }
        match arg {
            Arg::Option("help" | "version" | "print-defaults", _) => return None,
            Arg::Option("execute" | "batch", _) => session.one_shot = true,
            Arg::Option("host", value) => session.set_host(value.unwrap_or_default()),
            // None of these is shown. A wrong one can have an option glued to it.
            Arg::Option("user", Some(user)) => session.unclear |= !is_user(user),
            Arg::Option("port", Some(port)) => session.unclear |= !is_port(port),
            Arg::Option("socket", Some(path)) => session.unclear |= !is_path(path),
            Arg::Option("database", value) => {
                by_option = true;
                session.set_database(value.unwrap_or_default());
            }
            // The client fills its password argument with `x` and ends it after the first one, so that the rest stands
            // there as an argument of its own.
            Arg::Option("password" | "password1" | "password2" | "password3", value) => {
                erased = value == Some("x");
                blank |= value
                    .map(|value| {
                        value.trim_end_matches(|c: char| !c.is_alphanumeric() || c == '\u{30fc}')
                    })
                    .is_some_and(|value| value.is_empty() || AFTER_P.contains(&value));
            }
            Arg::Option(..) => {}
            Arg::Word(word) if after_erased && word.chars().all(|c| c == 'x') => {}
            Arg::Word(word) => {
                words += 1;
                session.set_database(word);
            }
            Arg::Unknown => session.unclear = true,
        }
    }
    // It takes the last of an option and one word for the database, and stops at more words. Who has named the database
    // and adds a word most likely meant a password, after a `-p` that takes none there.
    session.unclear |= words + usize::from(by_option) > 1;
    // So did one who wrote `--password= PASSWORD` or `-password PASSWORD`.
    session.unclear |= blank && words > 0;
    Some(session)
}

/// Finds a long option as `my_getopt` does: `_` is `-`, and a prefix can change what the option does.
fn find(table: &'static [Opt], name: &str) -> Option<(&'static str, Takes)> {
    let name = name.replace('_', "-");
    if let Some(found) = by_name(table, &name) {
        return Some(found);
    }
    if let Some(name) = name.strip_prefix("loose-") {
        // One it doesn't know is skipped.
        return find(table, name).or(Some((SWITCHED, Takes::Attached)));
    }
    if let Some(name) = name.strip_prefix("maximum-") {
        return find(table, name);
    }
    ["skip-", "disable-", "enable-", "autoset-"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix))
        .and_then(|name| find(table, name))
        .map(|_| (SWITCHED, Takes::Attached))
}
