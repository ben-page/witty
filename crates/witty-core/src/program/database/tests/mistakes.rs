//! No part of a password is shown, whatever mistake a command line with one has in it.

use std::collections::BTreeMap;

use super::*;

/// A password without anything to escape.
const WORD: &str = "Zq7RxV2m";

/// What separates in an address, in a connection text or in SQL.
const SEPARATORS: [&str; 15] = [
    "@", "/", "?", "#", "&", "=", ";", ",", "|", ":", " ", "%", "\\", "'", "\"",
];

/// What else stands where a separator belongs. NUL is a space outside quotes, which begins the next argument.
const MISTAKES: [&str; 12] = [
    "", "\0", "  ", "\t", "\n", "\u{a0}", "\u{2003}", "\u{3000}", "\u{2013}", "\u{2014}",
    "\u{2212}", "\u{30fc}",
];

/// The separators as a URL escapes them.
const ESCAPED: [&str; 11] = [
    "%40", "%2F", "%3F", "%23", "%26", "%3D", "%3B", "%2C", "%7C", "%3A", "%20",
];

/// The clients, the parts of the line, and what separates those.
type Form = (
    &'static [&'static str],
    &'static [&'static str],
    &'static str,
);

/// Ways to give a password. `PW` is the password, `<x>` is a separator `x`, and the parts can come in every order.
const FORMS: &[Form] = &[
    // PostgreSQL URLs.
    (
        &["psql", "pgcli"],
        &["postgres<://>u<:>PW<@>db-1</>staging", "-t"],
        "\0",
    ),
    (&["psql", "pgcli"], &["postgres<://>u<:>PW<@>db-1"], "\0"),
    (
        &["psql"],
        &[
            "-d<\0>postgres://u<:>PW<@>db-1<:>5432<,>db-2<:>5433</>staging<?>sslmode<=>require",
            "-h<\0>db-1",
        ],
        "\0",
    ),
    (
        &["psql", "pgcli"],
        &["postgres<://>db-1<?>password<=>PW"],
        "\0",
    ),
    (&["psql", "pgcli"], &["postgres<://>password<=>PW"], "\0"),
    (&["psql"], &["postgres://db-1<:>5432<?>password<=>PW"], "\0"),
    (
        &["psql"],
        &["postgres://[::1]<:>5432<?>password<=>PW"],
        "\0",
    ),
    (
        &["psql"],
        &["postgres://u<@>db-1<,>db-2</>staging<?>password<=>PW<&>sslmode<=>require"],
        "\0",
    ),
    (
        &["psql"],
        &[
            "postgres:///<?>host=db-1",
            "user=u",
            "dbname=staging",
            "password<=>PW",
        ],
        "&",
    ),
    // PostgreSQL connection texts.
    (
        &["psql", "pgcli"],
        &["host<=>db-1", "user=u", "dbname<=>staging", "password<=>PW"],
        " ",
    ),
    (
        &["psql"],
        &["host=db-1", "dbname=staging", "password<=><'>PW<'>"],
        " ",
    ),
    (&["psql"], &["password< ><=>< >PW", "dbname<=>staging"], " "),
    // PostgreSQL's `-W`, which takes no password.
    (
        &["psql", "pgcli"],
        &["-h<\0>db-1", "-U<\0>bob", "-p<\0>5432", "<->W<\0>PW"],
        "\0",
    ),
    (
        &["psql", "pgcli"],
        &["-h<\0>db-1", "-W<\0>PW", "staging"],
        "\0",
    ),
    (
        &["psql", "pgcli"],
        &["-h<\0>db-1", "-d<\0>staging", "-U<\0>bob", "-WPW"],
        "\0",
    ),
    (
        &["psql", "pgcli"],
        &["-h<\0>db-1", "-WdPW", "-U<\0>bob"],
        "\0",
    ),
    (&["psql", "pgcli"], &["-WhPW", "-U<\0>bob"], "\0"),
    (
        &["psql", "pgcli"],
        &["-h<\0>db-1", "<->-password<=>PW", "staging"],
        "\0",
    ),
    // MySQL.
    (
        &["mysql", "mariadb"],
        &["-h<\0>db-1", "-u<\0>root", "<->pPW", "staging"],
        "\0",
    ),
    (&["mysql"], &["-h<\0>db-1", "-u<\0>root", "<->pPW"], "\0"),
    (
        &["mysql", "mariadb"],
        &["-hdb-1", "-p<\0>PW", "-D<\0>staging"],
        "\0",
    ),
    (
        &["mysql"],
        &["-h<\0>db-1", "-u<\0>root", "-P<\0>3306", "-p<\0>PW"],
        "\0",
    ),
    (&["mysql"], &["-h<\0>db-1", "-p<\0>PW", "staging"], "\0"),
    (
        &["mysql", "mariadb"],
        &["--host<=>db-1", "<->-password<=>PW", "staging"],
        "\0",
    ),
    (
        &["mysql"],
        &["--host<=>db-1", "--password<=>PW", "--database<=>staging"],
        "\0",
    ),
    (&["mysql"], &["--host<=>db-1", "--password<=>PW"], "\0"),
    (&["mysql"], &["mysql<://>u<:>PW<@>db-1</>staging"], "\0"),
    // SQL Server.
    (
        &["sqlcmd"],
        &["-S<\0>db-1", "-d<\0>staging", "-U<\0>sa", "<->P<\0>PW"],
        "\0",
    ),
    (
        &["sqlcmd"],
        &["-S<\0>tcp<:>db-1<,>1433", "-d<\0>staging", "<->PPW"],
        "\0",
    ),
    (
        &["sqlcmd"],
        &[
            "-S<\0>db-1<\\>X",
            "--password<=>PW",
            "--database-name<=>staging",
        ],
        "\0",
    ),
    (
        &["sqlcmd"],
        &["-S<\0>Server<=>db-1<;>Database<=>staging<;>Password<=>PW"],
        "\0",
    ),
    (&["sqlcmd"], &["-S<\0>db-1<,>1433<;>Password<=>PW"], "\0"),
    (
        &["sqlcmd"],
        &["-S<\0>sqlserver<://>sa<:>PW<@>db-1", "-d<\0>staging"],
        "\0",
    ),
    (
        &["sqlcmd"],
        &["-d<\0>staging<;>Password<=>PW", "-S<\0>db-1"],
        "\0",
    ),
    // SQLite with encryption.
    (
        &["sqlite3"],
        &["file<:>data</>app.db<?>key<=>PW", "-box"],
        "\0",
    ),
    (&["sqlite3"], &["app.db<?>key<=>PW"], "\0"),
    (&["sqlite3"], &["app.db", "<->key<\0>PW"], "\0"),
    (&["sqlite3"], &["app.db", "-cmd<\0>pragma< >key<=>PW"], "\0"),
    (
        &["sqlite3"],
        &["app.db", "-cmd<\0>pragma<\0>key<=>PW"],
        "\0",
    ),
    (&["sqlite3"], &["pragma< >key<=>PW"], "\0"),
    (&["sqlite3"], &["pragma< >key<=><'>PW<'>"], "\0"),
    (&["sqlite3"], &["attach< >'a.db'< >as< >a< >key< >PW"], "\0"),
    (&["sqlite3"], &["values< ><(>PW<)>"], "\0"),
];

/// Why a part of a password can be shown after all. In each of these the client itself reads the line as a correct one
/// that has a name where the password stands, and nothing tells the two apart.
fn reads_correctly(argv: &[&str]) -> Option<&'static str> {
    let plain = |text: &str| {
        text.chars()
            .all(|c| c.is_alphanumeric() || "-._".contains(c))
    };
    let word = |at: usize| {
        argv.get(at + 1)
            .is_some_and(|word| word.split(' ').all(plain))
    };
    // A second word would tell.
    let named = argv.contains(&"staging");
    let after =
        |option: fn(&&str) -> bool| !named && argv.iter().position(option).is_some_and(word);

    if after(|arg| ["-p", "-W", "--password"].contains(arg)) {
        return Some("one word alone after -p or -W");
    }
    if let Some(url) = argv.iter().find_map(|arg| arg.strip_prefix("postgres://")) {
        let address = url.strip_suffix("?sslmode=require").unwrap_or(url);
        let address = address.strip_suffix('?').unwrap_or(address);
        let once = |separator: char| address.matches(separator).count() < 2;
        let right = once('@') && once('/') && address.split(['@', '/', ':', ',']).all(plain);
        return right.then_some("a URL that libpq reads as a plain host and database");
    }
    if after(|arg| arg.starts_with("-p") || arg.starts_with("--password=") || arg.contains("key="))
    {
        return Some("the rest of a password with a space in it and no quotes around it");
    }
    let glued = |arg: &&str| {
        let name = ["--host=", "-h"]
            .iter()
            .find_map(|option| arg.strip_prefix(option));
        let name = name.unwrap_or(arg);
        let option = ["-p", "-P", "-W"]
            .iter()
            .any(|option| name.contains(option));
        name.split(',').all(plain) && !name.starts_with('-') && (option || name.starts_with('p'))
    };
    argv[1..]
        .iter()
        .any(glued)
        .then_some("no separator at all between a name and the password or its option")
}

/// `parts` in every order.
fn orders<'a>(parts: &[&'a str]) -> Vec<Vec<&'a str>> {
    if parts.len() < 2 {
        return vec![parts.to_vec()];
    }
    let mut all = Vec::new();
    for at in 0..parts.len() {
        let mut others = parts.to_vec();
        let first = others.remove(at);
        for mut order in orders(&others) {
            order.insert(0, first);
            all.push(order);
        }
    }
    all
}

/// The line that `form` is the plan of, once as it should be, and once for each mistake in place of each separator.
fn lines(form: &str) -> Vec<String> {
    let pieces: Vec<(&str, &str)> = form
        .split('<')
        .map(|piece| piece.split_once('>').unwrap_or(("", piece)))
        .collect();
    let line = |wrong: Option<(usize, &str)>| {
        let mut line = String::new();
        for (at, (separator, after)) in pieces.iter().enumerate() {
            line += wrong
                .filter(|wrong| wrong.0 == at)
                .map_or(separator, |wrong| wrong.1);
            line += after;
        }
        line
    };
    let mut lines = vec![line(None)];
    for (at, (own, _)) in pieces.iter().enumerate().skip(1) {
        let own = *own;
        let twice = [own, own].concat();
        let spaced = [[own, " "], [" ", own], [own, "\0"], ["\0", own]].map(|both| both.concat());
        let escaped = ESCAPED.iter().filter(|_| form.contains("://"));
        let wrong = SEPARATORS.iter().chain(&MISTAKES).chain(escaped).copied();
        let wrong = wrong
            .chain([twice.as_str()])
            .chain(spaced.iter().map(String::as_str));
        lines.extend(wrong.map(|wrong| line(Some((at, wrong)))));
    }
    lines
}

/// Passwords with a separator in them that isn't escaped, or that is.
fn passwords() -> Vec<String> {
    let separators = SEPARATORS
        .iter()
        .chain(&MISTAKES)
        .chain(&ESCAPED)
        .filter(|s| !s.is_empty());
    separators
        .flat_map(|separator| {
            let (start, end) = WORD.split_at(4);
            [
                format!("12{separator}{WORD}"),
                format!("{separator}{WORD}"),
                format!("{WORD}{separator}"),
                format!("{start}{separator}{end}"),
            ]
        })
        .collect()
}

/// How often each reason of [`reads_correctly`] let a part of a password be shown.
type Excused = BTreeMap<&'static str, usize>;

/// Checks every line with each of its passwords.
fn check_form(&(clients, parts, between): &Form, passwords: &[String]) -> Excused {
    let (mut excused, mut shown) = (Excused::new(), Vec::new());
    for order in orders(parts) {
        for (at, line) in lines(&order.join(&format!("<{between}>")))
            .iter()
            .enumerate()
        {
            // A mistake beside each of them as well would be too many.
            let few =
                ["", "12@", "12/", "12,", "12?", "12 ", "12\0"].map(|start| [start, WORD].concat());
            for password in if at == 0 { passwords } else { &few } {
                let line = line.replace("PW", password);
                for client in clients {
                    let argv: Vec<&str> = [*client].into_iter().chain(line.split('\0')).collect();
                    let fact = DatabaseProvider.recognise(&command(&argv));
                    let Some(place) = fact.and_then(|fact| fact.place) else {
                        continue;
                    };
                    let all = [
                        place.label(),
                        place.heading(),
                        place.title(None),
                        format!("{place:?}"),
                    ]
                    .concat();
                    let letters: Vec<char> = password.chars().collect();
                    let part = |part: &[char]| all.contains(&part.iter().collect::<String>());
                    if !letters.windows(4).any(part) {
                        continue;
                    }
                    match reads_correctly(&argv) {
                        Some(reason) => *excused.entry(reason).or_default() += 1,
                        None => shown.push(format!("{argv:?}: {}", place.label())),
                    }
                }
            }
        }
    }
    assert!(
        shown.is_empty(),
        "{} shown:\n{}",
        shown.len(),
        shown.join("\n")
    );
    excused
}

#[test]
fn no_mistake_shows_a_part_of_a_password() {
    let passwords = &passwords();
    let mut excused = Excused::new();
    std::thread::scope(|scope| {
        let check = |form| scope.spawn(move || check_form(form, passwords));
        let forms: Vec<_> = FORMS.iter().map(check).collect();
        for form in forms {
            for (reason, times) in form.join().expect("the failure is above") {
                *excused.entry(reason).or_default() += times;
            }
        }
    });
    assert_eq!(excused.len(), 4, "a reason that nothing needs: {excused:?}");
}
