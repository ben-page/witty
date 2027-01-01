//! What the program in front of a terminal says about where the terminal is working, and how that is named.

#[cfg(any(test, feature = "conformance"))]
pub mod conformance;
mod database;
mod ssh;

use std::fmt;
use std::net::IpAddr;

pub use database::DatabaseProvider;
pub use ssh::SshProvider;

/// The front program. Its `Debug` prints the name and the argument count, never an argument.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ForegroundCommand {
    /// The program's name (`/proc/<pid>/comm`).
    pub name: String,
    /// Its arguments, the program itself included.
    pub argv: Vec<String>,
    /// Whether its input is the terminal.
    pub stdin_is_terminal: bool,
}

// By hand: an argument can hold a password.
impl fmt::Debug for ForegroundCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ForegroundCommand")
            .field("name", &self.name)
            .field("arguments", &self.argv.len())
            .field("stdin_is_terminal", &self.stdin_is_terminal)
            .finish()
    }
}

impl ForegroundCommand {
    /// The arguments after the first one whose file name is `program`, so an interpreter's are skipped.
    /// `None` when none is: nothing then says where the program's own arguments start.
    #[must_use]
    pub fn args_of(&self, program: &str) -> Option<&[String]> {
        let named = |arg: &String| arg.rsplit('/').next() == Some(program);
        let at = self.argv.iter().position(named)?;
        Some(&self.argv[at + 1..])
    }
}

/// Recognises one kind of program from its name and arguments, and says where it works.
///
/// `recognise` has no error: what it can't read it leaves out. Both questions are pure, so they may be
/// asked on any thread and never block, and calls don't depend on each other. It never keeps or returns a
/// password.
pub trait ProgramProvider: Send + Sync {
    /// A short, stable name for the provider.
    fn id(&self) -> &'static str;
    /// Whether a program called `name` (`/proc/<pid>/comm`) can be this provider's. Only such a program's
    /// arguments are read, because that read can wait for the program: answer for few names, of programs
    /// that use little memory.
    fn answers_for(&self, name: &str) -> bool;
    /// What `command` says, or `None` when it isn't this provider's or says nothing: always for a name it
    /// doesn't [answer for](Self::answers_for), and without arguments. Input that isn't the terminal has no prompt.
    fn recognise(&self, command: &ForegroundCommand) -> Option<ProgramFact>;
}

/// What a provider read from a command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramFact {
    /// Where the program works, when the command names it.
    pub place: Option<Place>,
    /// Set when the program is at an interactive prompt.
    pub prompt: Option<Prompt>,
}

/// An interactive prompt. `failure_exit` is the one exit code that still means Failed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    /// The exit code, if there is one.
    pub failure_exit: Option<i32>,
}

/// Somewhere a terminal works other than this machine's shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// Another machine, over ssh or mosh.
    Ssh {
        /// The host as typed.
        host: String,
    },
    /// A database client. Without a server and a database, all that is known is the client.
    Database {
        /// The client program.
        program: String,
        /// The server the command names.
        host: Option<String>,
        /// The database the command names.
        database: Option<String>,
    },
}

impl Place {
    /// The command that gets there: `ssh` (also for mosh), or the database program.
    #[must_use]
    pub fn command(&self) -> &str {
        match self {
            Self::Ssh { .. } => "ssh",
            Self::Database { program, .. } => program,
        }
    }

    /// Every command that can get there: a place over ssh doesn't say whether mosh led to it.
    pub(crate) fn commands(&self) -> impl Iterator<Item = &str> {
        let mosh = matches!(self, Self::Ssh { .. }).then_some("mosh");
        std::iter::once(self.command()).chain(mosh)
    }

    /// Whether it says where the terminal is: a database client alone doesn't.
    #[must_use]
    pub fn is_named(&self) -> bool {
        match self {
            Self::Ssh { host } => !host.is_empty(),
            Self::Database { host, database, .. } => host.is_some() || database.is_some(),
        }
    }

    /// The short name of the place.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Ssh { host } => host.clone(),
            Self::Database {
                program,
                host,
                database,
            } => match (database, host) {
                (Some(database), Some(host)) => format!("{database}@{host}"),
                (Some(only), None) | (None, Some(only)) => only.clone(),
                (None, None) => program.clone(),
            },
        }
    }

    /// The name over a group of terminals in this place.
    #[must_use]
    pub fn heading(&self) -> String {
        match self {
            Self::Ssh { .. } => self.label(),
            Self::Database { program, .. } => format!("{} ({program})", self.label()),
        }
    }

    /// The name of a terminal here: the label, then the title `theirs` that the remote side set, without
    /// the host it may start with. A database's name is always the label and the client: `theirs` is not
    /// used.
    #[must_use]
    pub fn title(&self, theirs: Option<&str>) -> String {
        let after = match self {
            Self::Ssh { host } => theirs.map_or("", |title| without_host(title, host)),
            Self::Database {
                host: None,
                database: None,
                ..
            } => "",
            Self::Database { program, .. } => program,
        };
        let label = self.label();
        if after.is_empty() {
            label
        } else {
            format!("{label} · {after}")
        }
    }
}

/// The most characters of a machine's name in fish's title.
const FISH_NAME_CHARS: usize = 10;

/// `title` without a leading `host`, `user@host`, `host:` or `[host]`, as shells write their titles. A host name
/// with a domain also matches its first part, which is what a prompt's `\h` gives.
fn without_host<'a>(title: &'a str, host: &str) -> &'a str {
    let short = host
        .split_once('.')
        .filter(|_| host.parse::<IpAddr>().is_err())
        .map(|(first, _)| first);
    if let Some((shown, rest)) = title.strip_prefix('[').and_then(|t| t.split_once(']')) {
        let named = [Some(host), short].into_iter().flatten().any(|name| {
            let cut = name
                .char_indices()
                .nth(FISH_NAME_CHARS)
                .map_or(name, |(end, _)| &name[..end]);
            shown.eq_ignore_ascii_case(name) || shown.eq_ignore_ascii_case(cut)
        });
        if named {
            return rest.strip_prefix(' ').unwrap_or(rest);
        }
    }
    let after_user = title
        .split_once('@')
        .filter(|(user, _)| !user.contains([' ', ':']))
        .map(|(_, rest)| rest);
    for start in [after_user, Some(title)].into_iter().flatten() {
        for name in [Some(host), short].into_iter().flatten() {
            let named = start
                .get(..name.len())
                .is_some_and(|head| head.eq_ignore_ascii_case(name));
            if !named {
                continue;
            }
            let rest = &start[name.len()..];
            if rest.is_empty() {
                return "";
            }
            if let Some(rest) = rest.strip_prefix(':') {
                return rest.trim_start();
            }
        }
    }
    title
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ssh(host: &str) -> Place {
        Place::Ssh { host: host.into() }
    }

    fn database(host: Option<&str>, database: Option<&str>) -> Place {
        Place::Database {
            program: "psql".into(),
            host: host.map(Into::into),
            database: database.map(Into::into),
        }
    }

    #[test]
    fn the_host_comes_first_and_is_not_repeated() {
        let p = ssh("build-box");
        assert_eq!(p.title(None), "build-box");
        assert_eq!(p.title(Some("")), "build-box");
        assert_eq!(p.title(Some("htop")), "build-box · htop");
        assert_eq!(
            p.title(Some("deploy@build-box: ~/app")),
            "build-box · ~/app"
        );
        assert_eq!(p.title(Some("build-box:~")), "build-box · ~");
        assert_eq!(p.title(Some("build-box")), "build-box");
        assert_eq!(p.title(Some("me@build-box")), "build-box");
        assert_eq!(p.title(Some("Build-Box: ~")), "build-box · ~");
        assert_eq!(
            p.title(Some("build-boxes: 3")),
            "build-box · build-boxes: 3"
        );
        assert_eq!(
            p.title(Some("me@ip-10-0-1-5: ~")),
            "build-box · me@ip-10-0-1-5: ~"
        );
        assert_eq!(
            p.title(Some("mail bob@build-box: hi")),
            "build-box · mail bob@build-box: hi"
        );
        let long = ssh("build-box.example.com");
        assert_eq!(
            long.title(Some("me@build-box: ~")),
            "build-box.example.com · ~"
        );
        assert_eq!(ssh("10.0.1.5").title(Some("10: ten")), "10.0.1.5 · 10: ten");
        assert_eq!(ssh("::1").title(Some("me@::1: ~")), "::1 · ~");
    }

    /// fish starts its title over ssh with the machine's name in brackets, cut to 10 characters.
    #[test]
    fn a_host_in_brackets_is_not_repeated() {
        for (host, theirs, title) in [
            ("build-box", "[build-box] ~/app", "build-box · ~/app"),
            ("build-box", "[Build-Box] ~", "build-box · ~"),
            ("build-box", "[build-box]", "build-box"),
            ("build-box", "[build-box] ", "build-box"),
            (
                "build-box.example.com",
                "[build-box] make ~/app",
                "build-box.example.com · make ~/app",
            ),
            ("staging-build-1", "[staging-bu] ~", "staging-build-1 · ~"),
            (
                "staging-build-1.example.com",
                "[staging-bu] ~",
                "staging-build-1.example.com · ~",
            ),
            ("db-1.example.com", "[db-1.examp] ~", "db-1.example.com · ~"),
            ("büro-rechner", "[büro-rechn] ~", "büro-rechner · ~"),
            ("::1", "[::1] ~", "::1 · ~"),
            ("192.168.100.7", "[192] ~", "192.168.100.7 · [192] ~"),
            ("build-box", "[build] ~", "build-box · [build] ~"),
            (
                "build-box",
                "[build-boxes] ~",
                "build-box · [build-boxes] ~",
            ),
            (
                "staging-build-1",
                "[staging-b] ~",
                "staging-build-1 · [staging-b] ~",
            ),
            ("build-box", "[2/5] make", "build-box · [2/5] make"),
            ("build-box", "[build-box ~", "build-box · [build-box ~"),
            (
                "build-box",
                "make [build-box]",
                "build-box · make [build-box]",
            ),
        ] {
            assert_eq!(ssh(host).title(Some(theirs)), title);
        }
    }

    #[test]
    fn a_database_is_named_by_what_the_command_names() {
        let both = database(Some("db-1"), Some("staging"));
        assert_eq!(
            (both.title(None), both.heading()),
            ("staging@db-1 · psql".into(), "staging@db-1 (psql)".into())
        );
        let db = database(None, Some("staging"));
        assert_eq!(db.title(None), "staging · psql");
        assert_eq!(db.heading(), "staging (psql)");
        // A database client's name has a fixed form: another title isn't added.
        assert_eq!(db.title(Some("htop")), "staging · psql");
        assert_eq!(database(Some("db-1"), None).title(None), "db-1 · psql");
        assert_eq!(database(None, None).title(Some("psql -d x")), "psql");
        assert_eq!(db.command(), "psql");
        assert_eq!(ssh("build-box").command(), "ssh");
        assert_eq!(ssh("build-box").heading(), "build-box");
        assert_eq!(ssh("build-box").label(), "build-box");
    }

    #[test]
    fn a_client_alone_is_no_named_place() {
        assert!(!database(None, None).is_named());
        assert!(!ssh("").is_named());
        for named in [
            ssh("build-box"),
            database(Some("db-1"), None),
            database(None, Some("staging")),
        ] {
            assert!(named.is_named(), "{named:?}");
        }
    }

    #[test]
    fn debug_output_of_a_command_holds_no_argument() {
        let command = ForegroundCommand {
            name: "mysql".into(),
            argv: vec!["mysql".into(), "-psecret".into()],
            stdin_is_terminal: true,
        };
        let shown = format!("{command:?} {command:#?}");
        assert!(shown.contains("mysql") && shown.contains('2'), "{shown}");
        assert!(!shown.contains("secret"), "{shown}");
    }

    #[test]
    fn the_arguments_start_after_the_program() {
        let command = |argv: &[&str]| ForegroundCommand {
            name: "ssh".into(),
            argv: argv.iter().map(|a| (*a).to_owned()).collect(),
            stdin_is_terminal: true,
        };
        assert_eq!(command(&["ssh", "a"]).args_of("ssh").unwrap(), ["a"]);
        assert_eq!(
            command(&["/bin/sh", "/tmp/bin/ssh", "a", "ssh"])
                .args_of("ssh")
                .unwrap(),
            ["a", "ssh"]
        );
        // Nothing names the program, so no argument can be told from an interpreter's.
        assert_eq!(command(&["ssh-wrapper", "a"]).args_of("ssh"), None);
        assert_eq!(command(&[]).args_of("ssh"), None);
    }
}
