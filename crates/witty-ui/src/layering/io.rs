//! The I/O scan: the UI names no file or process I/O and starts no settings
//! thread (standards §1.1, ADR-0053). It matches paths and imports (`use`
//! trees expanded, so a group or a rename cannot hide one), not bare
//! identifiers: `ProfileState::load` is the UI's own. It reads the crate's
//! non-test code that `layering` walks, and holds the banned names, the `use`
//! expander and the tests of both.

use std::path::Path;

use super::{scan, scan_crate};

/// Paths no UI code may name, as segments; a path that starts with one is
/// found. `std::env` alone is found only as an import of the module (which
/// would let `env::var` through); `std::env::temp_dir` is not.
const BANNED: &[&[&str]] = &[
    &["std", "fs"],
    &["std", "process"],
    &["std", "env", "var"],
    &["std", "env", "var_os"],
    &["std", "env", "vars"],
    &["witty_config", "io"],
    &["witty_config", "load"],
    &["witty_config", "load_with_installed"],
    &["witty_config", "watch"],
    &["witty_config", "watch_changes"],
    &["witty_config", "write_settings"],
    &["witty_config", "SettingsFile"],
    &["witty_config", "Saved"],
    &["witty_config", "Watcher"],
    // A renamed crate root (`use std as s;`) hides every path below it.
    &["std", RENAMED],
    &["witty_config", RENAMED],
];

/// The marker `use_paths` puts after a crate root that a `use` renames.
const RENAMED: &str = "<renamed>";

/// Modules whose glob import (`use m::*`) would bring a banned name in.
const BANNED_GLOBS: &[&[&str]] = &[&["witty_config"], &["std", "env"]];

/// How many files the UI has without its tests: a scan that reads fewer has
/// lost the module tree, not proved the rule.
const MIN_FILES: usize = 100;

/// The banned name `path` is, as written (`std::fs`), if it is one.
fn banned(path: &[&str]) -> Option<String> {
    let path: Vec<&str> = path.iter().copied().filter(|s| !s.is_empty()).collect();
    let hit = BANNED.iter().any(|b| path.starts_with(b))
        || path == ["std", "env"]
        || (path.last() == Some(&"*")
            && BANNED_GLOBS.iter().any(|g| path[..path.len() - 1] == **g));
    hit.then(|| path.join("::"))
}

/// Every full path of the `use` tree at `t[i..]` (after the `use` keyword),
/// as segments, and the index after the tree. A rename names the original
/// path; a `self` is the group's own path; a glob ends in `*`.
fn use_paths<'a>(t: &[&'a str], mut i: usize, prefix: &[&'a str]) -> (Vec<Vec<&'a str>>, usize) {
    let mut path: Vec<&'a str> = prefix.to_vec();
    let mut out = Vec::new();
    loop {
        match t.get(i).copied() {
            Some("::") => i += 1,
            Some("{") => {
                i += 1;
                loop {
                    let (inner, next) = use_paths(t, i, &path);
                    out.extend(inner);
                    i = next;
                    match t.get(i).copied() {
                        Some(",") => i += 1,
                        Some("}") => {
                            i += 1;
                            break;
                        }
                        _ => return (out, i),
                    }
                    if t.get(i) == Some(&"}") {
                        i += 1;
                        break;
                    }
                }
                return (out, i);
            }
            Some("*") => {
                path.push("*");
                i += 1;
            }
            Some("as") => {
                // The rename's name: the original path stands, but a renamed
                // crate root is found, as the new name hides what is below it
                // (`use std as s`, and `use std::{self as s}`).
                if path.len() == 1 {
                    path.push(RENAMED);
                }
                i += 2;
            }
            Some(seg)
                if seg == "_" || seg.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') =>
            {
                if seg != "self" || path.len() == prefix.len() && prefix.is_empty() {
                    path.push(seg);
                }
                i += 1;
            }
            _ => break,
        }
    }
    if path.len() > prefix.len() || !prefix.is_empty() {
        out.push(path);
    }
    (out, i)
}

/// The banned names the tokens use: in each `use` tree expanded, and in each
/// path written out.
pub(super) fn banned_names(t: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < t.len() {
        // `extern crate std as s;` renames a crate root as a `use` would.
        if t[i] == "extern" && t.get(i + 1) == Some(&"crate") {
            if let Some(&name) = t.get(i + 2) {
                let path = if t.get(i + 3) == Some(&"as") {
                    vec![name, RENAMED]
                } else {
                    vec![name]
                };
                found.extend(banned(&path));
            }
            i += 3;
            continue;
        }
        if t[i] == "use" {
            let (paths, next) = use_paths(t, i + 1, &[]);
            found.extend(paths.iter().filter_map(|p| banned(p)));
            i = next;
            continue;
        }
        let ident = |s: &str| s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
        // A path starts at an identifier that does not continue another
        // (`a::b`'s `b`); a leading `::` does not continue one.
        let continues = i >= 1 && t[i - 1] == "::" && i >= 2 && ident(t[i - 2]);
        if ident(t[i]) && !continues {
            let mut path = vec![t[i]];
            let mut k = i + 1;
            while t.get(k) == Some(&"::") && t.get(k + 1).is_some_and(|s| ident(s)) {
                path.push(t[k + 1]);
                k += 2;
            }
            found.extend(banned(&path));
            i = k;
            continue;
        }
        i += 1;
    }
    found
}

#[test]
fn the_ui_names_no_file_or_process_io() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (found, read, unread) = scan_crate(&src);
    let read = read.len();
    assert!(
        read >= MIN_FILES,
        "read {read} files, want at least {MIN_FILES}: the module tree was lost"
    );
    assert!(
        unread.is_empty(),
        "files that are neither reached from lib.rs nor test-only: {unread:?}"
    );
    assert!(
        found.is_empty(),
        "the UI names file or process I/O (go through a port):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_matcher_finds_io_in_every_form() {
    let names = |src: &str| scan(src).found;
    for (src, want) in [
        ("use std::fs;", &["std::fs"][..]),
        ("use std::{fs, io};", &["std::fs"]),
        (
            "use std::{collections::{HashMap, HashSet}, fs::File};",
            &["std::fs::File"],
        ),
        ("use std::fs as files;", &["std::fs"]),
        ("use std as s; s::fs::read(p);", &["std::<renamed>"]),
        // A crate root renamed in a group, or as an extern crate.
        ("use std::{self as s}; s::fs::read(p);", &["std::<renamed>"]),
        (
            "use witty_config::{self as c, Settings};",
            &["witty_config::<renamed>"],
        ),
        ("extern crate std as s;", &["std::<renamed>"]),
        (
            "use witty_config as jc; jc::SettingsFile::start();",
            &["witty_config::<renamed>"],
        ),
        (
            "use witty_config::{Saved, Watcher};",
            &["witty_config::Saved", "witty_config::Watcher"],
        ),
        ("let t = std::fs::read(p);", &["std::fs::read"]),
        ("let t = ::std::fs::read(p);", &["std::fs::read"]),
        ("use std::process::Command;", &["std::process::Command"]),
        (
            "let c = std::process::Command::new(x);",
            &["std::process::Command::new"],
        ),
        ("let h = std::env::var(\"HOME\");", &["std::env::var"]),
        ("use std::env::var;", &["std::env::var"]),
        (
            "use std::env::{self, var_os};",
            &["std::env", "std::env::var_os"],
        ),
        ("use std::env;", &["std::env"]),
        ("use std::env::*;", &["std::env::*"]),
        ("use witty_config::*;", &["witty_config::*"]),
        (
            "use witty_config::{Settings, SettingsFile};",
            &["witty_config::SettingsFile"],
        ),
        // A rename names the original.
        (
            "use witty_config::{Settings, SettingsFile as F};",
            &["witty_config::SettingsFile"],
        ),
        (
            "use witty_config::io::write_settings as w;",
            &["witty_config::io::write_settings"],
        ),
        (
            "use witty_config::{load, watch_changes};",
            &["witty_config::load", "witty_config::watch_changes"],
        ),
        (
            "let l = witty_config::load(p, &b);",
            &["witty_config::load"],
        ),
        (
            "witty_config::load_with_installed(p, &b, &programs);",
            &["witty_config::load_with_installed"],
        ),
        (
            "witty_config::write_settings(p, &e)?;",
            &["witty_config::write_settings"],
        ),
        (
            "let w = witty_config::watch(p, b, f);",
            &["witty_config::watch"],
        ),
        (
            "fn f(w: witty_config::SettingsFile) {}",
            &["witty_config::SettingsFile"],
        ),
        (
            "pub use witty_config::io::Watcher;",
            &["witty_config::io::Watcher"],
        ),
        // Code after a string that holds `//` is still read.
        (
            "let u = \"https://x\"; std::fs::read(u);",
            &["std::fs::read"],
        ),
    ] {
        assert_eq!(names(src), want, "{src:?}");
    }
}

#[test]
fn the_matcher_passes_the_uis_own_names() {
    let names = |src: &str| scan(src).found;
    for src in [
        // Its own `load`, `watch` and `fs`-like names.
        "let s = ProfileState::load(&settings);",
        "fn load(s: &Settings) -> Self { watch(s); Self::load(s) }",
        "use witty_config::{Settings, SettingEdit, FileRead, entry};",
        "use std::collections::HashMap; use std::time::Instant;",
        "let t = std::env::temp_dir();",
        "let s = witty_config::Settings::default();",
        "extern crate std; use std::{self, collections::HashMap};",
        // Comments and strings name no code.
        "// use std::fs;\n/// [`witty_config::load`]\nfn f() {}",
        "let s = \"std::fs::read and witty_config::SettingsFile\";",
        "let r = r#\"std::process::Command\"#;",
        // A path is not a `use` of `std::fs` because a name ends in `fs`.
        "use std::sync::fsync::x; let refs = std::sync::Arc::new(1);",
    ] {
        assert_eq!(names(src), Vec::<String>::new(), "{src:?}");
    }
}

#[test]
fn test_code_is_not_read() {
    let names = |src: &str| scan(src).found;
    for src in [
        // The test module at the foot of a production file.
        "fn f() {}\n#[cfg(test)]\nmod tests {\n    use std::fs;\n    fn g() { std::fs::read(p); }\n}\n",
        // A test-only item, field, statement and block.
        "#[cfg(test)]\nuse std::fs;\nfn f() {}",
        "#[cfg(test)]\nfn g() { std::process::exit(1); }\nfn f() {}",
        "#[cfg(test)]\nimpl A { fn g() { std::fs::read(p); } }\nfn f() {}",
        "struct S {\n    a: u8,\n    #[cfg(test)]\n    rx: std::fs::File,\n    b: u8,\n}",
        "fn f() {\n    #[cfg(test)]\n    let x = std::fs::read(p);\n    g();\n}",
        "fn f() {\n    #[cfg(test)]\n    {\n        std::fs::read(p);\n    }\n}",
        "#[cfg(test)]\n#[allow(dead_code)]\nfn g<A, B>(a: A) { std::fs::read(p); }",
        // A test-only field whose type has a comma inside its generics.
        "struct S {\n    #[cfg(test)]\n    rx: HashMap<u8, std::fs::File>,\n    b: u8,\n}",
    ] {
        assert_eq!(names(src), Vec::<String>::new(), "{src:?}");
    }
    // The code after a test-only item is still read.
    assert_eq!(
        names("#[cfg(test)]\nfn g() {}\nfn f() { std::fs::read(p); }\n"),
        ["std::fs::read"]
    );
    assert_eq!(
        names("struct S {\n    #[cfg(test)]\n    a: u8,\n    b: std::fs::File,\n}"),
        ["std::fs::File"]
    );
    // A test-only field ends at its own comma: generics, a function type's
    // arrow and a visibility do not carry it past the next field.
    assert_eq!(
        names(
            "struct S {\n    #[cfg(test)]\n    pub(crate) a: Box<dyn Fn(u8, u8) -> HashMap<u8, u8>>,\n    b: std::fs::File,\n}"
        ),
        ["std::fs::File"]
    );
    // A test-only `mod name;` is not followed; a plain one is.
    let s = scan("#[cfg(test)]\nmod tests;\nmod real;\n#[cfg(test)]\npub(crate) mod more;");
    assert_eq!(s.modules, ["real"]);
    assert_eq!(s.test_modules, ["tests", "more"]);
}
