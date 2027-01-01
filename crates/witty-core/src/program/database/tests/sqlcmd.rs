//! How sqlcmd command lines are read.

use super::*;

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
        ("sqlcmd -d 'my app'", "", PROMPT),
        ("sqlcmd -D -S 'my source' -d staging", "staging", PROMPT),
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
    check_no_session(&[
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
