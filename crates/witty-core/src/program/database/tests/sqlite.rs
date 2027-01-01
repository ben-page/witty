//! How sqlite3 command lines are read.

use super::*;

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
