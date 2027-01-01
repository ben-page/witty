use super::DatabaseProvider;
use crate::{ForegroundCommand, Place, ProgramFact, ProgramProvider, Prompt};

mod mistakes;
mod mysql;
mod postgres;
mod sqlcmd;
mod sqlite;

const PROMPT: Option<Prompt> = Some(Prompt { failure_exit: None });

/// The program `argv`, run at a terminal.
fn command(argv: &[&str]) -> ForegroundCommand {
    ForegroundCommand {
        name: argv[0].rsplit('/').next().unwrap_or_default().into(),
        argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
        stdin_is_terminal: true,
    }
}

/// The arguments of a shell's command line. Single and double quotes hold an argument together.
fn split(line: &str) -> Vec<&str> {
    let mut args = Vec::new();
    let mut rest = line.trim_start();
    while let Some(first) = rest.chars().next() {
        let (arg, after) = match first {
            '\'' | '"' => rest[1..].split_once(first).expect("a closing quote"),
            _ => rest.split_once(' ').unwrap_or((rest, "")),
        };
        args.push(arg);
        rest = after.trim_start();
    }
    args
}

fn fact(line: &str) -> Option<ProgramFact> {
    DatabaseProvider.recognise(&command(&split(line)))
}

/// The place of a client whose command line has no clear name.
fn nameless(program: &str) -> Place {
    Place::Database {
        program: program.to_owned(),
        host: None,
        database: None,
    }
}

/// Checks the label of the place (empty: only the client is known) and the prompt of each command line. Names every
/// wrong one.
fn check(rows: &[(&str, &str, Option<Prompt>)]) {
    let wrong: Vec<String> = rows
        .iter()
        .filter_map(|&(line, label, prompt)| {
            let Some(fact) = fact(line) else {
                return Some(format!("nothing said of {line}"));
            };
            let program = split(line)[0];
            let right = fact.prompt == prompt
                && fact.place.as_ref().is_some_and(|place| match label {
                    "" => *place == nameless(program),
                    _ => {
                        place.is_named()
                            && (place.label(), place.command()) == (label.into(), program)
                    }
                });
            (!right).then(|| format!("{line}: {fact:?}"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// Checks that each command line is no session: only its client is known, and it leaves no prompt.
fn check_no_session(lines: &[&str]) {
    for line in lines {
        let only_the_client = ProgramFact {
            place: Some(nameless(split(line)[0])),
            prompt: None,
        };
        assert_eq!(fact(line), Some(only_the_client), "{line}");
    }
}

#[test]
fn a_database_and_its_prompt() {
    check(&[
        ("psql staging", "staging", PROMPT),
        ("psql -d staging", "staging", PROMPT),
        ("psql -dstaging", "staging", PROMPT),
        ("psql --dbname=staging", "staging", PROMPT),
        ("psql staging bob", "staging", PROMPT),
        ("psql -h db-1 staging", "staging@db-1", PROMPT),
        (
            "psql -U bob -h db-1 -p 5432 -d staging",
            "staging@db-1",
            PROMPT,
        ),
        ("pgcli -h db-1 staging", "staging@db-1", PROMPT),
        ("psql postgresql://db-1/staging", "staging@db-1", PROMPT),
        ("psql -h /run/postgresql staging", "staging", PROMPT),
        ("psql -h db-1", "db-1", PROMPT),
        ("psql", "", PROMPT),
        ("psql -U bob", "", PROMPT),
        ("psql -c 'select 1' staging", "staging", None),
        ("psql -f x.sql staging", "staging", None),
        ("psql -l", "", None),
        ("mysql -p staging", "staging", PROMPT),
        ("mysql -e 'select 1' staging", "staging", None),
        ("sqlcmd -S tcp:db-1,1433 -d staging", "staging@db-1", PROMPT),
        (r"sqlcmd -S 'db-1\X' -d staging", "staging@db-1", PROMPT),
        ("sqlcmd -S db-1 -Q 'select 1'", "db-1", None),
        ("sqlcmd -S db-1 -i x.sql", "db-1", None),
        ("sqlite3 data/app.db", "app.db", PROMPT),
        ("sqlite3 -readonly data/app.db", "app.db", PROMPT),
        ("sqlite3", "", PROMPT),
        ("sqlite3 :memory:", "", PROMPT),
        ("sqlite3 app.db 'select 1'", "app.db", None),
    ]);
}

/// Every way to put a password on a command line: the label, and whether that leaves a prompt.
const WITH_PASSWORD: &[(&str, &str, Option<Prompt>)] = &[
    (
        "psql postgres://u:secret@db-1:5432/staging?sslmode=require",
        "staging@db-1",
        PROMPT,
    ),
    (
        r#"psql "host=db-1 dbname=staging password='se cret'""#,
        "staging@db-1",
        PROMPT,
    ),
    ("mysql -h db-1 -psecret staging", "staging@db-1", PROMPT),
    (
        "mariadb --host=db-1 --password=secret -D staging",
        "staging@db-1",
        PROMPT,
    ),
    (
        "sqlcmd -S db-1 -d staging -U sa -P secret",
        "staging@db-1",
        PROMPT,
    ),
    // A PostgreSQL URL.
    ("psql postgres://u:secret@", "", PROMPT),
    ("psql postgres://u:secret@/staging", "staging", PROMPT),
    ("psql postgres://u:12@secret@db-1/staging", "", PROMPT),
    ("psql postgres://u:12/secret@db-1/staging", "", PROMPT),
    ("psql postgres://u:12/secret?x=@db-1/staging", "", PROMPT),
    ("psql postgres://u:12@secret?x=@db-1/staging", "", PROMPT),
    ("psql postgres://u:secret/staging", "", PROMPT),
    ("psql 'postgres://u:12@db-1 secret/staging'", "", PROMPT),
    ("psql 'postgres://u:x@db-1/12 secret'", "", PROMPT),
    ("psql -h db-1 postgres://u:secret@", "db-1", PROMPT),
    ("psql -h db-1 postgres://u:secret/staging", "", PROMPT),
    // The `@` of a password in the parameters ends no user name.
    ("psql 'postgres://db-1?password=12@secret'", "", PROMPT),
    ("pgcli 'postgres://db-1?password=12@secret'", "", PROMPT),
    ("psql 'postgres://db-1?12@secret'", "", PROMPT),
    ("psql 'postgres://db-1:5432?password=12@secret'", "", PROMPT),
    ("psql 'postgres://db-1:?password=12@secret'", "", PROMPT),
    ("psql 'postgres://db-1:5432?12@secret'", "", PROMPT),
    (
        "psql 'postgres://db-1:5432,db-2:5433?password=12@secret'",
        "",
        PROMPT,
    ),
    (
        "psql 'postgres://[::1]:5432?password=12@secret'",
        "",
        PROMPT,
    ),
    ("psql 'postgres://[::1?12@secret'", "", PROMPT),
    ("psql 'postgres://db-1:54x?password=12@secret'", "", PROMPT),
    ("psql 'postgres://db-1#password=12@secret'", "", PROMPT),
    ("psql 'postgres://db-1:5432#password=12@secret'", "", PROMPT),
    ("psql 'postgres://db-1&password=12@secret'", "", PROMPT),
    ("psql 'postgres://db-1;password=12@secret'", "", PROMPT),
    ("psql 'postgres://u:secret?12@db-1/staging'", "", PROMPT),
    ("psql 'postgres://u:secret#12@db-1/staging'", "", PROMPT),
    (
        "psql 'postgres://u:secret&12@db-1/staging'",
        "staging@db-1",
        PROMPT,
    ),
    // So does an address with a wrong separator before its parameters, or an escaped one.
    ("psql 'postgres://db-1 password=12@secret'", "", PROMPT),
    ("psql 'postgres://db-1:5432 password=12@secret'", "", PROMPT),
    ("psql 'postgres://db-1\u{a0}password=12@secret'", "", PROMPT),
    ("psql postgres://db-1,password=12@secret", "", PROMPT),
    ("psql postgres://db-1:5432,password=12@secret", "", PROMPT),
    ("psql postgres://password=12@secret", "", PROMPT),
    ("psql postgres://db-1%3Fpassword=12@secret", "", PROMPT),
    ("psql postgres://db-1%3Fpassword%3D12@secret", "", PROMPT),
    (
        "psql postgres://db-1:5432%3Fpassword%3D12@secret",
        "",
        PROMPT,
    ),
    ("psql postgres://u:12@secret @db-1/staging", "", PROMPT),
    ("psql postgres://u/secret @db-1/staging", "", PROMPT),
    ("psql postgres://db-1:5432:password:12@secret", "", PROMPT),
    ("psql 'postgres://db-1/staging#secret'", "", PROMPT),
    ("psql postgres://u:x@db-1/12%40secret", "", PROMPT),
    ("psql postgres://u:x@db-1/12%secret", "", PROMPT),
    ("psql postgres://u:x@db-1%3Asecret/staging", "", PROMPT),
    ("psql postgres://u:x@db-1/12%2540secret", "", PROMPT),
    ("psql Postgres://u:secret@db-1/staging", "", PROMPT),
    (
        "psql 'postgres://db-1/staging?user=u&password=secret'",
        "staging@db-1",
        PROMPT,
    ),
    (
        "psql -d postgresql://u:secret@db-1/staging",
        "staging@db-1",
        PROMPT,
    ),
    (
        "psql --dbname=postgresql://u:secret@db-1/staging",
        "staging@db-1",
        PROMPT,
    ),
    ("psql -h postgres://u:secret@db-1/staging", "", PROMPT),
    ("psql -h u:secret@db-1 staging", "", PROMPT),
    (
        "psql postgres://u:secret@db-1/staging -c 'select 1'",
        "staging@db-1",
        None,
    ),
    // PostgreSQL connection text.
    ("psql 'password=secret'", "", PROMPT),
    ("psql 'password=secret  dbname=staging'", "staging", PROMPT),
    (
        "psql 'dbname = staging password = secret host = db-1'",
        "staging@db-1",
        PROMPT,
    ),
    ("psql 'dbname=staging password=12 secret'", "", PROMPT),
    ("psql \"dbname=staging password='secret\"", "", PROMPT),
    // libpq separates at ASCII white space only.
    ("psql 'password=12\u{a0}dbname=secret'", "", PROMPT),
    (
        "psql 'host=db-1 password=12\u{2003}dbname=secret'",
        "db-1",
        PROMPT,
    ),
    ("psql 'password=12\u{85}dbname=secret'", "", PROMPT),
    ("psql 'staging;password=secret'", "", PROMPT),
    (
        "psql 'dbname=staging sslpassword=secret oauth_client_secret=secret'",
        "staging",
        PROMPT,
    ),
    ("psql 'dbname=u:secret@db-1 host=db-1'", "", PROMPT),
    // PostgreSQL options that can hold one.
    ("psql -v pw=secret staging", "staging", PROMPT),
    ("psql -vpw=secret staging", "staging", PROMPT),
    (
        r#"psql -c "alter role bob password 'secret'" staging"#,
        "staging",
        None,
    ),
    // `-W` takes no value, so this is one argument too many.
    ("psql -U bob -W secret staging", "", PROMPT),
    ("psql -d staging -U bob -W secret", "", PROMPT),
    ("psql --pass=secret staging", "", PROMPT),
    ("psql -h db-1 -U bob -Wdsecret", "", PROMPT),
    ("psql -Whsecret", "", PROMPT),
    ("pgcli -h db-1 -u bob -Wdsecret", "", PROMPT),
    ("pgcli -Whsecret", "", PROMPT),
    ("psql -W secret staging", "", PROMPT),
    ("psql -h db-1 -w secret staging", "", PROMPT),
    ("pgcli -h db-1 -w secret staging", "", PROMPT),
    ("psql -h db-1 -v pw secret staging", "", PROMPT),
    ("psql -h db-1 --set=pw secret staging", "", PROMPT),
    ("psql -h db-1 --variable pw= secret staging", "", PROMPT),
    ("psql -h db-1 --set==pw= secret staging", "", PROMPT),
    ("psql -h db-1 -v pw== secret staging", "", PROMPT),
    ("psql -h db-1 -v 'pw= ' secret staging", "", PROMPT),
    // A value that is an option: its own value is missing.
    ("psql -h db-1 -L -W secret", "", PROMPT),
    ("psql -h db-1 -f --password secret", "", None),
    ("pgcli -h db-1 --prompt -W secret", "", PROMPT),
    ("mysql -h db-1 --tee -p secret", "", PROMPT),
    ("mysql -h db-1 -e -p secret", "", None),
    ("psql -Z secret staging", "", PROMPT),
    (
        "pgcli postgres://u:secret@db-1/staging",
        "staging@db-1",
        PROMPT,
    ),
    (
        "pgcli 'host=db-1 dbname=staging password=secret'",
        "staging@db-1",
        PROMPT,
    ),
    (
        "pgcli --ssh-tunnel ssh://me:secret@build-box -h db-1 staging",
        "staging@db-1",
        PROMPT,
    ),
    ("pgcli mysql://u:secret@db-1/staging", "", PROMPT),
    (
        "pgcli --init-command \"set x.key='secret'\" staging",
        "staging",
        PROMPT,
    ),
    // MySQL and MariaDB.
    ("mysql -usa -psecret staging", "staging", PROMPT),
    ("mysql -Bpsecret staging", "staging", None),
    ("mysql --pass=secret staging", "staging", PROMPT),
    ("mysql --loose-password=secret staging", "staging", PROMPT),
    (
        "mysql --password1=secret --password2=secret --password3=secret staging",
        "staging",
        PROMPT,
    ),
    ("mysql -p secret staging", "", PROMPT),
    // A word beside `-D` can be a password too.
    ("mysql -h db-1 -D staging -u root -p secret", "", PROMPT),
    ("mysql -h db-1 -u root -p secret -D staging", "", PROMPT),
    (
        "mysql -h db-1 --database=staging --password secret",
        "",
        PROMPT,
    ),
    ("mariadb --password secret --database staging", "", PROMPT),
    // An option pasted with a dash that is none, and an option's value that is another option.
    ("mysql -h db-1 -u root \u{2013}psecret", "", PROMPT),
    ("mysql -h db-1 -u root \u{2014}psecret", "", PROMPT),
    ("mysql -h db-1 -u root \u{2212}psecret", "", PROMPT),
    ("mysql -h db-1 -u root \u{2e3a}psecret", "", PROMPT),
    ("mysql -h db-1 -u root \u{30fc}psecret", "", PROMPT),
    ("mysql -h db-1 staging\u{30fc}psecret", "", PROMPT),
    ("mysql -h db-1 'staging\u{a0}-psecret'", "", PROMPT),
    ("mysql -h db-1 '\u{a0}-psecret'", "", PROMPT),
    ("mysql -h db-1 '\u{a0}secret'", "", PROMPT),
    ("mysql -h db-1 'staging -psecret'", "", PROMPT),
    ("mysql -h db-1 --password= secret", "", PROMPT),
    ("mysql -h db-1 -u root -password secret", "", PROMPT),
    ("mysql -h db-1 -u root -pass secret", "", PROMPT),
    ("mysql -h db-1 -u root -passwd secret", "", PROMPT),
    ("mysql -h db-1 -u root -pwd secret", "", PROMPT),
    ("mysql -h db-1 -u root -pw secret", "", PROMPT),
    ("mysql -h db-1 -u root -password\u{30fc} secret", "", PROMPT),
    ("mysql -h db-1 -u root -p\u{30fc} secret", "", PROMPT),
    ("mysql -h db-1 -p= secret", "", PROMPT),
    ("mysql -h -psecret", "", PROMPT),
    ("mysql -h db-1 -D -psecret", "", PROMPT),
    ("mysql mysql://u:secret@db-1/staging", "", PROMPT),
    ("mysql mysql://u:12/secret", "", PROMPT),
    ("mysql -h u:secret@db-1 staging", "", PROMPT),
    (
        "mysql --init-command \"set password = 'secret'\" staging",
        "staging",
        PROMPT,
    ),
    (
        "mysql -e \"set password = 'secret'\" staging",
        "staging",
        None,
    ),
    ("mysql --passwd secret staging", "", PROMPT),
    // sqlcmd.
    ("sqlcmd -S db-1 -Usa -Psecret", "db-1", PROMPT),
    ("sqlcmd -S db-1 -P -secret", "db-1", PROMPT),
    ("sqlcmd -S db-1 --password secret", "db-1", PROMPT),
    ("sqlcmd -S db-1 --password=secret", "db-1", PROMPT),
    ("sqlcmd -S db-1 -P 12 -z secret", "db-1", PROMPT),
    ("sqlcmd -S db-1 --change-password secret", "db-1", PROMPT),
    ("sqlcmd -S db-1 -P 12 -Z secret", "db-1", None),
    ("sqlcmd -S db-1 --change-password-exit=secret", "db-1", None),
    (
        "sqlcmd -S db-1 -v a=1 pw=secret -d staging",
        "staging@db-1",
        PROMPT,
    ),
    ("sqlcmd -S db-1 -P se cret", "", PROMPT),
    ("sqlcmd -S sqlserver://sa:secret@db-1", "", PROMPT),
    ("sqlcmd -S 'db-1;Password=secret' -d staging", "", PROMPT),
    ("sqlcmd -S db-1 -d 'staging;Password=secret'", "", PROMPT),
    ("sqlcmd -S 12,secret@db-1 -d staging", "", PROMPT),
    (r"sqlcmd -S '12\secret@db-1'", "", PROMPT),
    (r"sqlcmd -S 'tcp:12\x,secret@db-1'", "", PROMPT),
    (r"sqlcmd -S '\\12\secret@db-1'", "", PROMPT),
    ("sqlcmd -S 'db-1,1433;Password=secret'", "", PROMPT),
    ("sqlcmd -S -Psecret", "", PROMPT),
    // SQLite with encryption.
    ("sqlite3 'file:data/app.db?key=secret'", "app.db", PROMPT),
    ("sqlite3 'file:data/app.db?key=12/secret'", "app.db", PROMPT),
    (
        "sqlite3 -cmd \"pragma key='secret'\" app.db",
        "app.db",
        PROMPT,
    ),
    ("sqlite3 app.db \"pragma key='secret'\"", "app.db", None),
    ("sqlite3 -nonce secret app.db", "app.db", PROMPT),
    ("sqlite3 -key secret app.db", "", PROMPT),
    ("sqlite3 .key secret app.db", "", None),
    ("sqlite3 -init -key secret app.db", "", None),
    ("sqlite3 .key/secret app.db", "", None),
    ("sqlite3 -init ' -key' secret", "", PROMPT),
    ("sqlite3 -init \u{2013}key secret", "", PROMPT),
    ("sqlite3 -cmd -key secret", "", PROMPT),
    ("sqlite3 -pagecache 1 -key secret", "", PROMPT),
    ("sqlite3 'app.db - key secret'", "", PROMPT),
    ("sqlite3 'app.db?key=12/secret'", "", PROMPT),
    ("sqlite3 key=12/secret", "", PROMPT),
    ("sqlite3 app.db,key=12/secret", "", PROMPT),
    ("sqlite3 'app.db|key=12/secret'", "", PROMPT),
    ("sqlite3 'app.db -key secret'", "", PROMPT),
    ("sqlite3 ' pragma key 12/secret'", "", PROMPT),
    ("sqlite3 'pragma key 12/secret'", "", PROMPT),
    ("sqlite3 'values (12/secret)'", "", PROMPT),
    ("sqlite3 -cmd pragma key=12/secret app.db", "", None),
    ("sqlite3 'app.db&key=12/secret'", "", PROMPT),
    ("sqlite3 'app.db#key=12/secret'", "", PROMPT),
    ("sqlite3 'app.db key=12/secret'", "", PROMPT),
    ("sqlite3 'FILE:app.db?key=12/secret'", "", PROMPT),
    ("sqlite3 'FILE:app.db&key=12/secret'", "", PROMPT),
    ("sqlite3 'file:app.db&key=12/secret'", "", PROMPT),
    ("sqlite3 file:app.db%3Fkey=12/secret", "", PROMPT),
    ("sqlite3 \"pragma key='12/secret'\"", "", PROMPT),
    ("sqlite3 'pragma key=\"12/secret\"'", "", PROMPT),
    ("sqlite3 'PRAGMA key=12/secret'", "", PROMPT),
    ("sqlite3 'PRAGMA key 12/secret'", "", PROMPT),
    ("sqlite3 'select*from 12/secret'", "", PROMPT),
    ("sqlite3 'app.db;key=12/secret'", "", PROMPT),
    ("sqlite3 \"key'12/secret\"", "", PROMPT),
    ("sqlite3 'key\"12/secret'", "", PROMPT),
    ("sqlite3 'key`12/secret'", "", PROMPT),
    (r"sqlite3 'key\12/secret'", "", PROMPT),
    ("sqlite3 \"attach 'a.db' as a key 'secret'\"", "", PROMPT),
    ("sqlite3 \u{2013}key=12/secret", "", PROMPT),
    ("sqlite3 postgres://u:12/secret", "", PROMPT),
    ("sqlite3 postgres://u:secret@db-1", "", PROMPT),
];

#[test]
fn no_password_reaches_a_place() {
    check(WITH_PASSWORD);
    for (line, ..) in WITH_PASSWORD {
        assert!(
            line.contains("secret") || line.contains("se cret"),
            "{line}"
        );
        let shown = format!("{:?}", fact(line));
        for part in ["cret", "12"] {
            assert!(!shown.contains(part), "{line}: {shown}");
        }
    }
}

#[test]
fn input_that_is_not_the_terminal_leaves_no_prompt() {
    for line in [
        "psql staging",
        "pgcli staging",
        "mysql staging",
        "mariadb staging",
        "sqlcmd -d staging",
        "sqlite3 staging",
        "sqlite3 -interactive staging",
    ] {
        let mut piped = command(&split(line));
        piped.stdin_is_terminal = false;
        let fact = DatabaseProvider.recognise(&piped).expect("a known client");
        assert_eq!(
            fact.place.map(|p| p.label()).as_deref(),
            Some("staging"),
            "{line}"
        );
        assert_eq!(fact.prompt, None, "{line}");
    }
}

#[test]
fn a_name_that_cannot_be_shown_is_left_out() {
    let mut shown = Vec::new();
    for argv in [
        ["psql", "sta\u{1b}ging"],
        ["psql", "--host=db\u{7}1"],
        ["psql", "postgres://db-1/sta%1Bging"],
        ["psql", "postgres://db-1/%FF"],
        ["psql", "postgres://db-1/a%00b"],
        ["mysql", "sta\nging"],
        ["sqlcmd", "-Sdb\u{9b}1"],
        ["sqlite3", "data/a\u{1b}pp.db"],
        ["sqlite3", "data/a\u{202e}pp.db"],
        ["mysql", "sta\u{2066}ging"],
        ["mysql", "sta\u{200b}ging"],
        ["mysql", "sta\u{200d}ging"],
        ["mysql", "sta\u{ad}ging"],
        ["mysql", "sta\u{2028}ging"],
        ["mysql", "sta\u{2060}ging"],
        ["mysql", "sta\u{3164}ging"],
        ["mysql", "-hdb\u{3164}1"],
        ["psql", "dbname=sta\u{feff}ging"],
        ["mysql", "staging\u{fe0f}"],
        ["mysql", "staging\u{180b}"],
        ["mysql", "staging\u{e0100}"],
        ["mysql", "sta\u{2800}ging"],
        ["mysql", "sta\u{17b4}ging"],
        ["mysql", "sta\u{13441}ging"],
        ["mysql", "sta\u{13442}ging"],
        ["mysql", "sta\u{16fe4}ging"],
        ["mysql", "\u{301}staging"],
    ] {
        let fact = DatabaseProvider.recognise(&command(&argv));
        let expected = ProgramFact {
            place: Some(nameless(argv[0])),
            prompt: PROMPT,
        };
        if fact != Some(expected) {
            shown.push(format!("{argv:?}"));
        }
    }
    assert_eq!(shown, [""; 0]);
}

/// Letters of any script are, with the marks on them, also those that stand alone in a name from macOS.
#[test]
fn a_name_in_any_script_is_shown() {
    for name in [
        "b\u{fc}ro",
        "bu\u{308}ro",
        "\u{65e5}\u{672c}\u{8a9e}",
        "\u{30c7}\u{30fc}\u{30bf}",
        "\u{30c6}\u{3099}\u{30fc}\u{30bf}",
        "\u{ff83}\u{ff9e}\u{ff70}\u{ff80}",
        "\u{939}\u{93f}\u{928}\u{94d}\u{926}\u{940}",
        "\u{645}\u{631}\u{62d}\u{628}\u{627}_\u{661}",
    ] {
        let place = DatabaseProvider
            .recognise(&command(&["mysql", name]))
            .and_then(|fact| fact.place);
        assert_eq!(place.map(|p| p.label()).as_deref(), Some(name));
    }
}

/// Only the arguments of a program with such a name are read.
#[test]
fn only_a_client_is_recognised() {
    for name in ["psql", "pgcli", "mysql", "mariadb", "sqlcmd", "sqlite3"] {
        assert!(name.len() <= 15, "more than the kernel keeps: {name}");
        assert!(DatabaseProvider.answers_for(name), "{name}");
        assert!(
            DatabaseProvider.recognise(&command(&[name])).is_some(),
            "{name}"
        );
    }
    for name in [
        "",
        "PSQL",
        "psql ",
        "pg_dump",
        "postgres",
        "mysqldump",
        "mysqld",
        "mariadbd",
        "mariadb-dump",
        "sqlite",
        "perl",
        "python3",
        "ssh",
    ] {
        assert!(!DatabaseProvider.answers_for(name), "{name:?}");
        let named_so = ForegroundCommand {
            name: name.into(),
            ..command(&["psql", "staging"])
        };
        assert_eq!(DatabaseProvider.recognise(&named_so), None, "{name:?}");
    }
    assert_eq!(DatabaseProvider.id(), "database");
}

/// A wrapper or an interpreter stands before the client's own arguments.
#[test]
fn the_arguments_start_after_the_client() {
    for (name, argv) in [
        // Debian's wrapper, before it becomes the real one.
        (
            "psql",
            &["/usr/bin/perl", "-w", "/usr/bin/psql", "staging"][..],
        ),
        ("psql", &["/usr/lib/postgresql/18/bin/psql", "staging"]),
        ("pgcli", &["/usr/bin/python3", "/usr/bin/pgcli", "staging"]),
    ] {
        let run = ForegroundCommand {
            name: name.into(),
            ..command(argv)
        };
        let place = DatabaseProvider.recognise(&run).and_then(|fact| fact.place);
        assert_eq!(
            place.map(|p| p.label()).as_deref(),
            Some("staging"),
            "{argv:?}"
        );
    }
    // Nothing says where the client's own arguments start.
    for argv in [&["-psql", "staging"][..], &["sh", "staging"]] {
        let renamed = ForegroundCommand {
            name: "psql".into(),
            ..command(argv)
        };
        assert_eq!(DatabaseProvider.recognise(&renamed), None, "{argv:?}");
    }
}
