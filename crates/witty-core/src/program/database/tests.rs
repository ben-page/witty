use super::DatabaseProvider;
use crate::{ForegroundCommand, Place, ProgramFact, ProgramProvider, Prompt};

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

/// Checks the label of the place (empty: no place) and the prompt of each command line. Names every wrong one.
fn check(rows: &[(&str, &str, Option<Prompt>)]) {
    let wrong: Vec<String> = rows
        .iter()
        .filter_map(|&(line, label, prompt)| {
            let Some(fact) = fact(line) else {
                return Some(format!("nothing said of {line}"));
            };
            let place = fact.place.as_ref();
            let shown = place.map_or_default(Place::label);
            let named = place.is_none_or(|place| place.command() == split(line)[0]);
            let right = named && (shown.as_str(), fact.prompt) == (label, prompt);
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

/// Checks that each command line is no session at all.
fn check_silent(lines: &[&str]) {
    for line in lines {
        assert_eq!(fact(line), None, "{line}");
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
    (
        "psql 'postgres://u:secret?12@db-1/staging'",
        "staging@db-1",
        PROMPT,
    ),
    (
        "psql 'postgres://u:secret#12@db-1/staging'",
        "staging@db-1",
        PROMPT,
    ),
    (
        "psql 'postgres://u:secret&12@db-1/staging'",
        "staging@db-1",
        PROMPT,
    ),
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
    ("psql --pass=secret staging", "staging", PROMPT),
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
    ("sqlite3 'app.db?key=12/secret'", "", PROMPT),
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
fn a_name_that_cannot_be_shown_is_no_place() {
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
    ] {
        let fact = DatabaseProvider.recognise(&command(&argv));
        let expected = ProgramFact {
            place: None,
            prompt: PROMPT,
        };
        if fact != Some(expected) {
            shown.push(format!("{argv:?}"));
        }
    }
    assert_eq!(shown, [""; 0]);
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

#[test]
fn psql_options() {
    check(&[
        ("psql -qAtX staging", "staging", PROMPT),
        ("psql staging -h db-1", "staging@db-1", PROMPT),
        ("psql -Xhdb-1 staging", "staging@db-1", PROMPT),
        (
            "psql --host db-1 --port 5432 --username bob staging",
            "staging@db-1",
            PROMPT,
        ),
        (
            "psql -F , -R ; -P pager=off -T x -o out -L log staging",
            "staging",
            PROMPT,
        ),
        ("psql --hos=db-1 staging", "staging@db-1", PROMPT),
        ("psql -d staging bob", "staging", PROMPT),
        ("psql -d web -d staging", "staging", PROMPT),
        ("psql -- -x staging", "", PROMPT),
        ("psql --no staging", "", PROMPT),
        ("psql -h ::1 staging", "staging@::1", PROMPT),
        ("psql -h @socket staging", "", PROMPT),
        ("psql --cluster 18/main staging", "staging", PROMPT),
        ("psql -d", "", PROMPT),
        // An option it doesn't have: what follows may be its value.
        ("psql --new-option staging", "", PROMPT),
        ("psql -h db-1 --new-option staging", "", PROMPT),
        ("psql -J staging -c x", "", None),
        ("psql --comm 'select 1' staging", "staging", None),
        ("psql --list -h db-1", "db-1", None),
        ("psql --file=x.sql", "", None),
        // A service names neither a host nor a database.
        ("psql service=prod", "", PROMPT),
    ]);
    check_silent(&[
        "psql --help",
        "psql -?",
        "psql --help=variables",
        "psql -V",
        "psql --version staging",
    ]);
}

#[test]
fn postgres_connection_texts() {
    check(&[
        ("psql postgres://", "", PROMPT),
        ("psql postgres:///staging", "staging", PROMPT),
        ("psql -h db-1 postgres:///staging", "staging@db-1", PROMPT),
        (
            "psql -h db-1 postgres://db-2/staging",
            "staging@db-2",
            PROMPT,
        ),
        ("psql postgres://db-1", "db-1", PROMPT),
        ("psql postgres://db-1:5432", "db-1", PROMPT),
        ("psql postgres://db-1?sslmode=require", "db-1", PROMPT),
        ("psql postgres://[::1]:5432/staging", "staging@::1", PROMPT),
        ("psql postgres://[::1/staging", "", PROMPT),
        ("psql postgres://[::1]x/staging", "", PROMPT),
        (
            "psql postgres://db-1:1,db-2:2/staging",
            "staging@db-1,db-2",
            PROMPT,
        ),
        (
            "psql postgres://%2Frun%2Fpostgresql/staging",
            "staging",
            PROMPT,
        ),
        ("psql postgres://db-1/my%20app", "my app@db-1", PROMPT),
        (
            "psql 'postgres:///?host=db-1&dbname=staging'",
            "staging@db-1",
            PROMPT,
        ),
        (
            "psql postgres:///staging?host=/run/postgresql",
            "staging",
            PROMPT,
        ),
        ("psql postgres://db-1/staging?sslmode", "", PROMPT),
        ("psql postgres://db-1/staging?a=b=c", "", PROMPT),
        (
            "psql 'hostaddr=192.0.2.1 dbname=staging'",
            "staging@192.0.2.1",
            PROMPT,
        ),
        (
            "psql 'host=db-1 hostaddr=192.0.2.1 dbname=staging'",
            "staging@db-1",
            PROMPT,
        ),
        (
            "psql 'host=/run/postgresql dbname=staging'",
            "staging",
            PROMPT,
        ),
        (r"psql 'dbname=my\ app'", "my app", PROMPT),
        (r#"psql "dbname='it\'s'""#, "it's", PROMPT),
        ("psql -h db-1 dbname=staging", "staging@db-1", PROMPT),
        ("psql '=x dbname=staging'", "", PROMPT),
        ("psql 'dbname=staging host'", "", PROMPT),
    ]);
}

#[test]
fn pgcli_options() {
    check(&[
        ("pgcli", "", PROMPT),
        ("pgcli -u bob -p 5432 -W staging", "staging", PROMPT),
        ("pgcli -d staging bob", "staging", PROMPT),
        (
            "pgcli --warn all --row-limit 10 --prompt x staging",
            "staging",
            PROMPT,
        ),
        ("pgcli --less-chatty -t -y staging", "staging", PROMPT),
        // It names a connection in the configuration.
        ("pgcli -D prod", "", PROMPT),
        ("pgcli --dsn prod -h db-1", "", PROMPT),
        ("pgcli -c 'select 1' staging", "staging", None),
        ("pgcli -f x.sql staging", "staging", None),
        ("pgcli -l -h db-1", "db-1", None),
        ("pgcli --ping -h db-1", "db-1", None),
        ("pgcli -n staging", "", PROMPT),
    ]);
    check_silent(&[
        "pgcli -v",
        "pgcli --version",
        "pgcli --help",
        "pgcli --list-dsn",
    ]);
}

#[test]
fn mysql_options() {
    check(&[
        ("mysql", "", PROMPT),
        ("mariadb staging", "staging", PROMPT),
        (
            "mysql -hdb-1 -uroot -P 3306 staging",
            "staging@db-1",
            PROMPT,
        ),
        ("mysql staging -h db-1", "staging@db-1", PROMPT),
        ("mysql -h db-1", "db-1", PROMPT),
        ("mysql --database staging", "staging", PROMPT),
        ("mysql -D web staging", "", PROMPT),
        ("mysql staging -D web", "", PROMPT),
        (
            "mysql -S /run/mysqld/mysqld.sock staging",
            "staging",
            PROMPT,
        ),
        (
            "mysql --defaults-file=my.cnf --login-path=prod staging",
            "staging",
            PROMPT,
        ),
        (
            "mysql --default-character-set utf8mb4 staging",
            "staging",
            PROMPT,
        ),
        (
            "mysql --default_character_set utf8mb4 staging",
            "staging",
            PROMPT,
        ),
        ("mysql --max_allowed_packet=1G staging", "staging", PROMPT),
        // A value that is optional is never the next argument.
        ("mysql --password staging", "staging", PROMPT),
        ("mysql --pager staging", "staging", PROMPT),
        ("mysql --ssl staging", "staging", PROMPT),
        (
            "mysql --skip-ssl --disable-pager staging",
            "staging",
            PROMPT,
        ),
        ("mysql --enable-local-infile staging", "staging", PROMPT),
        ("mysql --loose-new-option staging", "staging", PROMPT),
        ("mysql --skip-new-option staging", "", PROMPT),
        ("mysql --new-option staging", "", PROMPT),
        ("mysql -k staging", "", PROMPT),
        // A switched-off option takes no value.
        ("mysql --skip-tee staging", "staging", PROMPT),
        ("mysql --maximum-max-join-size 5 staging", "staging", PROMPT),
        ("mysql --execute=x staging", "staging", None),
        ("mysql --exec 'select 1' staging", "staging", None),
        ("mysql -B staging", "staging", None),
        ("mysql web staging", "", PROMPT),
    ]);
    check_silent(&[
        "mysql --help",
        "mysql -?",
        "mysql -I",
        "mysql -V",
        "mariadb --version",
        "mysql --print-defaults staging",
    ]);
}

/// The client overwrites its password argument with `x` and ends it after the first, so the rest is an argument of its
/// own.
#[test]
fn a_password_that_mysql_has_erased_is_no_database() {
    for erased in [
        &["-px", "xxxx"][..],
        &["-px", ""],
        &["-px"],
        &["--password=x", "xxxx"],
    ] {
        let argv = [&["mysql", "-h", "db-1"], erased, &["staging"]].concat();
        let place = DatabaseProvider
            .recognise(&command(&argv))
            .and_then(|fact| fact.place);
        assert_eq!(
            place.map(|p| p.label()).as_deref(),
            Some("staging@db-1"),
            "{argv:?}"
        );
        let argv = [&["mysql", "-h", "db-1"], erased].concat();
        let place = DatabaseProvider
            .recognise(&command(&argv))
            .and_then(|fact| fact.place);
        assert_eq!(
            place.map(|p| p.label()).as_deref(),
            Some("db-1"),
            "{argv:?}"
        );
    }
    check(&[
        ("mysql -p xxxx", "xxxx", PROMPT),
        ("mysql -px web", "web", PROMPT),
    ]);
}

#[test]
fn sqlcmd_options() {
    check(&[
        ("sqlcmd", "", PROMPT),
        ("sqlcmd -E", "", PROMPT),
        ("sqlcmd -Sdb-1 -dstaging", "staging@db-1", PROMPT),
        (
            "sqlcmd --server db-1 --database-name=staging",
            "staging@db-1",
            PROMPT,
        ),
        ("sqlcmd -S TCP:db-1 -d staging", "staging@db-1", PROMPT),
        (r"sqlcmd -S 'np:\\db-1\pipe\sql\query'", "db-1", PROMPT),
        (r"sqlcmd -S '\\db-1\pipe\sql\query'", "db-1", PROMPT),
        ("sqlcmd -S admin:db-1", "db-1", PROMPT),
        (r"sqlcmd -S 'db-1\SQL_2$x, 1433'", "db-1", PROMPT),
        ("sqlcmd -S tcp:::1,1433", "::1", PROMPT),
        ("sqlcmd -S . -d staging", "staging", PROMPT),
        ("sqlcmd -S (local) -d staging", "staging", PROMPT),
        (r"sqlcmd -S '.\X' -d staging", "staging", PROMPT),
        ("sqlcmd -S db-1:1433 -d staging", "", PROMPT),
        // With `-D`, `-S` names a data source, not a host.
        ("sqlcmd -D -S prod -d staging", "staging", PROMPT),
        ("sqlcmd -S db-1 -q 'select 1'", "db-1", PROMPT),
        // The value of these may be left out, or follow in Go's.
        ("sqlcmd -N -S db-1 -C", "db-1", PROMPT),
        ("sqlcmd -N true -C -S db-1", "db-1", PROMPT),
        ("sqlcmd -Ns -r1 -k2 -X1 -p1 -S db-1", "db-1", PROMPT),
        ("sqlcmd -r 1 -k 2 -X -p -S db-1", "db-1", PROMPT),
        ("sqlcmd -h -1 -W -w 200 -s , -S db-1", "db-1", PROMPT),
        ("sqlcmd -f 65001 -M -S db-1", "db-1", PROMPT),
        ("sqlcmd -i a.sql b.sql -S db-1", "db-1", None),
        ("sqlcmd -S db-1 --query=x", "db-1", None),
        ("sqlcmd -S db-1 --input-file x.sql", "db-1", None),
        ("sqlcmd -O -S db-1", "", PROMPT),
        ("sqlcmd -S db-1 staging", "", PROMPT),
        // Go's own commands; the server is in its configuration.
        ("sqlcmd query", "", PROMPT),
        ("sqlcmd query -d staging", "staging", PROMPT),
        (
            "sqlcmd query 'select 1' --database staging",
            "staging",
            None,
        ),
        ("sqlcmd query -t 'select 1'", "", None),
        ("sqlcmd query --query 'select 1'", "", None),
        ("sqlcmd query --verbosity 3", "", PROMPT),
        ("sqlcmd query -S db-1", "", PROMPT),
    ]);
    check_silent(&[
        "sqlcmd -?",
        "sqlcmd --help",
        "sqlcmd --version",
        "sqlcmd -L",
        "sqlcmd -Lc",
        "sqlcmd query --help",
        "sqlcmd create mssql",
        "sqlcmd config view",
        "sqlcmd start",
    ]);
}

#[test]
fn sqlite_options() {
    check(&[
        ("sqlite3 --readonly data/app.db", "app.db", PROMPT),
        ("sqlite3 -header -csv app.db", "app.db", PROMPT),
        ("sqlite3 app.db -box", "app.db", PROMPT),
        ("sqlite3 -separator , -init x.sql app.db", "app.db", PROMPT),
        ("sqlite3 -lookaside 512 128 app.db", "app.db", PROMPT),
        ("sqlite3 --pagecache 4096 10 app.db", "app.db", PROMPT),
        ("sqlite3 -- -box app.db", "", None),
        ("sqlite3 /srv/a=b/app.db", "app.db", PROMPT),
        ("sqlite3 '/srv/my data/app (1).db'", "app (1).db", PROMPT),
        ("sqlite3 /srv/@work/app.db", "app.db", PROMPT),
        ("sqlite3 file:data/app.db?mode=ro", "app.db", PROMPT),
        ("sqlite3 file:///work/app.db#x", "app.db", PROMPT),
        ("sqlite3 file::memory:", "", PROMPT),
        ("sqlite3 :memory: 'select 1'", "", None),
        ("sqlite3 file:my%20app.db", "", PROMPT),
        ("sqlite3 ''", "", PROMPT),
        ("sqlite3 -batch app.db", "app.db", None),
        ("sqlite3 -A -cf x.sqlar a.txt", "", None),
        ("sqlite3 app.db -Ac a.txt", "app.db", None),
        ("sqlite3 -append app.db", "app.db", PROMPT),
        ("sqlite3 -runtests a.test", "", None),
        // A dot command or a script is run, and the database is the next one.
        ("sqlite3 .tables", "", None),
        ("sqlite3 '.read x.sql' app.db", "app.db", None),
        ("sqlite3 x.SQL", "", None),
        ("sqlite3 .app.db", ".app.db", PROMPT),
        ("sqlite3 ../app.db", "app.db", PROMPT),
        ("sqlite3 -new-option app.db", "", PROMPT),
        // It doesn't take a shortened name.
        ("sqlite3 -read app.db", "", PROMPT),
    ]);
    check_silent(&[
        "sqlite3 -version",
        "sqlite3 --help",
        "sqlite3 app.db -version",
    ]);
}
