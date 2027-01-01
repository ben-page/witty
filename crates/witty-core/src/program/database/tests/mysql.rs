//! How mysql and mariadb command lines are read.

use super::*;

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
        ("mysql --password= -D staging", "staging", PROMPT),
        ("mysql --password= staging", "", PROMPT),
        ("mysql -u '' staging", "staging", PROMPT),
        ("mysql --user= staging", "staging", PROMPT),
        ("mysql --port= staging", "staging", PROMPT),
        ("mysql --socket= staging", "staging", PROMPT),
        ("mysql -p-x1 staging", "staging", PROMPT),
        (r"mysql -u 'EXAMPLE\bob' staging", "staging", PROMPT),
        ("mysql --prompt '-> ' staging", "staging", PROMPT),
        ("mysql -u 'root\u{a0}-p' staging", "", PROMPT),
        ("mysql -P 3306-p staging", "", PROMPT),
        ("mysql -h db-1,db-2 staging", "", PROMPT),
        ("mysql -S /run/x.sock\u{2013}p staging", "", PROMPT),
        ("mysql -h fe80::1 büro_2.$x", "büro_2.$x@fe80::1", PROMPT),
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
    check_no_session(&[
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
