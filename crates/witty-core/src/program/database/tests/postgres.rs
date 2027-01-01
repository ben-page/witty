//! How psql and pgcli command lines are read.

use super::*;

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
        ("psql -h db-1,db-2 staging", "staging@db-1,db-2", PROMPT),
        ("psql -h db-1,-x staging", "", PROMPT),
        (
            "psql -h db-1,db-2 -p 5432,5433 staging",
            "staging@db-1,db-2",
            PROMPT,
        ),
        (
            "psql -h db-1,db-2 -p 5432, staging",
            "staging@db-1,db-2",
            PROMPT,
        ),
        ("psql -p 5432,5433-W staging", "", PROMPT),
        ("psql -U '' staging", "staging", PROMPT),
        ("psql -p '' staging", "staging", PROMPT),
        (
            r"psql -U 'EXAMPLE\bob' -h db-1 staging",
            "staging@db-1",
            PROMPT,
        ),
        (r"psql -U 'EXAMPLE\-W' staging", "", PROMPT),
        ("psql -w staging", "staging", PROMPT),
        ("psql -wAt staging", "staging", PROMPT),
        ("psql -w staging bob", "", PROMPT),
        ("psql -v ON_ERROR_STOP staging", "staging", PROMPT),
        ("psql -v a=1 staging bob", "staging", PROMPT),
        ("psql -F - -P null=- -L log staging", "staging", PROMPT),
        ("psql -f - staging", "staging", None),
        ("psql -c '-- nothing' staging", "staging", None),
        ("psql -W staging", "staging", PROMPT),
        ("psql -U me@work staging", "staging", PROMPT),
        // An option glued to the value before it.
        ("psql -U 'bob\u{a0}-W' staging", "", PROMPT),
        ("psql -p 5432-W staging", "", PROMPT),
        ("psql staging 'bob\u{a0}-W'", "", PROMPT),
        ("psql -h /run/x\u{2013}W staging", "", PROMPT),
        ("psql -XW -h db-1 staging", "staging@db-1", PROMPT),
        // Letters after `W` may be meant as the password; psql reads them as options.
        ("psql -WX staging", "", PROMPT),
        ("psql -Wc 'select 1' staging", "", None),
        ("psql -Wl", "", None),
        ("psql -W staging bob", "", PROMPT),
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
    check_no_session(&[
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
        (
            "psql postgres://bob.w-1:p%40ss!@db-1.example.com:5432/staging",
            "staging@db-1.example.com",
            PROMPT,
        ),
        (
            "psql postgres://bob@[::1]:5432,db-2/staging",
            "staging@::1,db-2",
            PROMPT,
        ),
        ("psql postgres://me%40work:x@db-1/staging", "", PROMPT),
        ("psql 'postgres://db-1/staging?db-1=x'", "", PROMPT),
        ("psql postgres://db-1%2Cdb-2/staging", "", PROMPT),
        ("psql postgres://db-1/staging bob", "", PROMPT),
        ("psql -d 'dbname=staging' bob", "", PROMPT),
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
        ("psql postgres://db-1/my%20app", "", PROMPT),
        ("psql postgres://db-1/my%2Dapp", "my-app@db-1", PROMPT),
        ("psql postgres://db-1/b%C3%BCro", "büro@db-1", PROMPT),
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
        (r"psql 'dbname=my\ app'", "", PROMPT),
        (r"psql 'dbname=sta\ging'", "staging", PROMPT),
        (
            r#"psql "password='it\'s' dbname='sta\ging'""#,
            "staging",
            PROMPT,
        ),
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
        (
            "pgcli -h db-1,db-2 -p 5432,5433 staging",
            "staging@db-1,db-2",
            PROMPT,
        ),
        ("pgcli -u '' -p '' staging", "staging", PROMPT),
    ]);
    check_no_session(&[
        "pgcli -v",
        "pgcli --version",
        "pgcli --help",
        "pgcli --list-dsn",
    ]);
}
