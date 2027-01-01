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
