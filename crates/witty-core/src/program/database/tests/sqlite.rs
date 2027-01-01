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
        (
            "sqlite3 '/srv/my data/app.v2.sqlite3'",
            "app.v2.sqlite3",
            PROMPT,
        ),
        ("sqlite3 'C++ notes/app.db'", "app.db", PROMPT),
        ("sqlite3 'my notes.db'", "my notes.db", PROMPT),
        ("sqlite3 'Notes - 2026.db'", "Notes - 2026.db", PROMPT),
        ("sqlite3 '/home/bob/Music - Live/app.db'", "app.db", PROMPT),
        ("sqlite3 '- app.db'", "", PROMPT),
        ("sqlite3 'my -/app.db'", "", PROMPT),
        ("sqlite3 'app two.DB'", "app two.DB", PROMPT),
        ("sqlite3 .tables app.db", "app.db", None),
        ("sqlite3 .tables 'my notes.db'", "", None),
        ("sqlite3 '.read x.sql' app.db 'select 1'", "app.db", None),
        ("sqlite3 app.db .tables .schema", "app.db", None),
        ("sqlite3 app.db '.open other.db'", "app.db", None),
        ("sqlite3 app.db other.db", "", None),
        ("sqlite3 app.db vacuum", "app.db", None),
        ("sqlite3 app.db 'select id from main.db'", "app.db", None),
        ("sqlite3 'my notes.db' .tables", "my notes.db", None),
        ("sqlite3 x.sql 'my notes.db'", "my notes.db", None),
        ("sqlite3 -separator - -nullvalue - app.db", "app.db", PROMPT),
        ("sqlite3 bücher/日本.db", "日本.db", PROMPT),
        // A name with spaces counts only when it ends like a database: SQL has spaces too.
        ("sqlite3 'my notes'", "", PROMPT),
        ("sqlite3 'my data/notes'", "", PROMPT),
        ("sqlite3 data/notes", "notes", PROMPT),
        // Any other character costs the name, also in a folder.
        ("sqlite3 /srv/a=b/app.db", "", PROMPT),
        ("sqlite3 '/srv/app (1).db'", "", PROMPT),
        ("sqlite3 /srv/@work/app.db", "", PROMPT),
        ("sqlite3 'my  data/app.db'", "", PROMPT),
        ("sqlite3 'my -data/app.db'", "", PROMPT),
        ("sqlite3 data/", "", PROMPT),
        ("sqlite3 -cmd .tables app.db", "app.db", PROMPT),
        ("sqlite3 -cmd 'select 1' app.db", "app.db", PROMPT),
        ("sqlite3 app.db -cmd .tables", "app.db", PROMPT),
        ("sqlite3 app.db -cmd .tables 'select 1'", "", None),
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
    check_no_session(&[
        "sqlite3 -version",
        "sqlite3 --help",
        "sqlite3 app.db -version",
    ]);
}
