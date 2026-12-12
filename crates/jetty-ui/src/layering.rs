//! The crate's layering rule (standards §1.1, plan 17 D3): the UI does no
//! file or process I/O and starts no settings thread. Config and client
//! state reach it through injected ports (`SettingsPort`, `FileReader`,
//! `ClientStateStore`); `apps/client` builds the adapters.
//!
//! Beside it, the window's production functions carry no test hooks
//! ([`production_functions_carry_no_test_hooks`]): tests drive the window
//! through the same `send`, `drain` and `handle` it runs, over an in-memory
//! connection, so no function body holds a `#[cfg(test)]` statement or a
//! `cfg!(test)`, and no production item is `#[cfg(not(test))]`.
//!
//! The scan reads the crate's non-test code: from `lib.rs` it follows each
//! `mod name;` that is not under `#[cfg(test)]`, and drops every item,
//! field, statement or block that is. It matches paths and imports (`use`
//! trees expanded, so a group or a rename cannot hide one), not bare
//! identifiers: `ProfileState::load` is the UI's own.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Paths no UI code may name, as segments; a path that starts with one is
/// found. `std::env` alone is found only as an import of the module (which
/// would let `env::var` through); `std::env::temp_dir` is not.
const BANNED: &[&[&str]] = &[
    &["std", "fs"],
    &["std", "process"],
    &["std", "env", "var"],
    &["std", "env", "var_os"],
    &["std", "env", "vars"],
    &["jetty_config", "io"],
    &["jetty_config", "load"],
    &["jetty_config", "watch"],
    &["jetty_config", "watch_changes"],
    &["jetty_config", "write_settings"],
    &["jetty_config", "SettingsFile"],
    &["jetty_config", "Saved"],
    &["jetty_config", "Watcher"],
    // A renamed crate root (`use std as s;`) hides every path below it.
    &["std", RENAMED],
    &["jetty_config", RENAMED],
];

/// The marker `use_paths` puts after a crate root that a `use` renames.
const RENAMED: &str = "<renamed>";

/// Modules whose glob import (`use m::*`) would bring a banned name in.
const BANNED_GLOBS: &[&[&str]] = &[&["jetty_config"], &["std", "env"]];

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

/// What a file's non-test code holds.
struct Scan {
    /// The banned names it uses, in order.
    found: Vec<String>,
    /// The modules it declares with `mod name;`, not under `#[cfg(test)]`.
    modules: Vec<String>,
    /// The modules it declares with `mod name;` under `#[cfg(test)]`.
    test_modules: Vec<String>,
    /// A `#[path]` attribute: the scan does not follow it.
    path_attr: bool,
}

/// The non-test tokens of `tokens`: every `#[cfg(test)]` item, field,
/// statement and block removed. The test-only `mod name;` declarations are
/// returned beside.
fn without_test_code<'a>(tokens: &[&'a str]) -> (Vec<&'a str>, Vec<String>) {
    const CFG_TEST: [&str; 7] = ["#", "[", "cfg", "(", "test", ")", "]"];
    let mut kept = Vec::new();
    let mut test_modules = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i..].starts_with(&CFG_TEST) {
            i += CFG_TEST.len();
            i = skip_attributes(tokens, i);
            let end = item_end(tokens, i);
            if let Some(m) = module_declared(&tokens[i..end]) {
                test_modules.push(m.to_owned());
            }
            i = end;
        } else {
            kept.push(tokens[i]);
            i += 1;
        }
    }
    (kept, test_modules)
}

/// The index after the attributes (`#[…]`) that start at `i`.
fn skip_attributes(t: &[&str], mut i: usize) -> usize {
    while t.get(i) == Some(&"#") && t.get(i + 1) == Some(&"[") {
        i = block_end(t, i + 1);
    }
    i
}

/// The index after the bracketed group that opens at `i` (`(`, `[` or `{`).
fn block_end(t: &[&str], i: usize) -> usize {
    let mut depth = 0usize;
    for (k, &tok) in t.iter().enumerate().skip(i) {
        match tok {
            "(" | "[" | "{" => depth += 1,
            ")" | "]" | "}" => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return k + 1;
                }
            }
            _ => {}
        }
    }
    t.len()
}

/// The index after the item, field, statement or block that starts at `i`:
/// at the first `;` (or `,`, for a field, a match arm or an argument) outside
/// brackets, or after the first `{…}` block of an item. A field (`[pub…]
/// name: Type,`) ends at a comma outside its type's `<…>` too (a `<` in a
/// test-only struct literal's field, `a: x < y,`, would carry it on: none is
/// written).
fn item_end(t: &[&str], mut i: usize) -> usize {
    const ITEMS: [&str; 14] = [
        "fn", "impl", "mod", "use", "struct", "enum", "trait", "const", "static", "type", "pub",
        "unsafe", "async", "extern",
    ];
    let mut name = i;
    if t.get(name) == Some(&"pub") {
        name += 1;
        if t.get(name) == Some(&"(") {
            name = block_end(t, name);
        }
    }
    let field = t.get(name + 1) == Some(&":")
        && t.get(name)
            .is_some_and(|n| n.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_'));
    let is_item = !field && t.get(i).is_some_and(|k| ITEMS.contains(k));
    // The depth inside a field's generics; `->` closes none.
    let mut angle = 0usize;
    while i < t.len() {
        match t[i] {
            "<" if field => {
                angle += 1;
                i += 1;
            }
            ">" if field => {
                if t[i - 1] != "-" {
                    angle = angle.saturating_sub(1);
                }
                i += 1;
            }
            "," if angle > 0 => i += 1,
            ";" => return i + 1,
            "," if !is_item => return i + 1,
            "}" | ")" | "]" => return i,
            "{" => {
                let end = block_end(t, i);
                // `let x = { … };` and `match x { … },` go on to their end.
                return if is_item || t.get(end).is_none_or(|n| !matches!(*n, ";" | ",")) {
                    end
                } else {
                    end + 1
                };
            }
            "(" | "[" => i = block_end(t, i),
            _ => i += 1,
        }
    }
    t.len()
}

/// `name` of an item that is `[pub …] mod name ;`.
fn module_declared<'a>(item: &[&'a str]) -> Option<&'a str> {
    let at = item.iter().position(|t| *t == "mod")?;
    match item.get(at + 1..at + 3)? {
        [name, ";"] => Some(name),
        _ => None,
    }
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
fn banned_names(t: &[&str]) -> Vec<String> {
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

/// `src` as identifiers, `::`, string and char literals (each one opaque
/// token) and single other characters; whitespace and comments dropped.
fn tokens(src: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(c) = rest.chars().next() {
        let comment = rest.starts_with("//") || rest.starts_with("/*");
        let len = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").map_or(rest.len(), |end| end + 2)
        } else if let Some(len) = raw_string_len(rest) {
            len
        } else if c == '"' {
            string_len(rest)
        } else if c == '\'' {
            char_len(rest)
        } else if c.is_ascii_alphabetic() || c == '_' {
            rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len())
        } else if rest.starts_with("::") {
            2
        } else {
            c.len_utf8()
        };
        if !(c.is_whitespace() || comment) {
            out.push(&rest[..len]);
        }
        rest = &rest[len..];
    }
    out
}

/// The length of the raw string literal `src` starts with, if any.
fn raw_string_len(src: &str) -> Option<usize> {
    let body = src.strip_prefix('b').unwrap_or(src).strip_prefix('r')?;
    let hashes = body.len() - body.trim_start_matches('#').len();
    let open = src.len() - body.len() + hashes;
    if !src[open..].starts_with('"') {
        return None;
    }
    let close = format!("\"{}", "#".repeat(hashes));
    Some(
        src[open + 1..]
            .find(&close)
            .map_or(src.len(), |end| open + 1 + end + close.len()),
    )
}

/// The length of the string literal `src` starts with (at its `"`).
fn string_len(src: &str) -> usize {
    let bytes = src.as_bytes();
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    src.len()
}

/// The length of the char literal `src` starts with (at its `'`), or 1 for
/// a lifetime's quote.
fn char_len(src: &str) -> usize {
    let after = &src[1..];
    if after.starts_with('\\') {
        return after
            .get(2..)
            .and_then(|s| s.find('\''))
            .map_or(1, |end| end + 4);
    }
    match after.chars().next() {
        Some(c) if after[c.len_utf8()..].starts_with('\'') => c.len_utf8() + 2,
        _ => 1,
    }
}

/// What `src`'s non-test code holds.
fn scan(src: &str) -> Scan {
    let all = tokens(src);
    let path_attr = all.windows(3).any(|w| w == ["#", "[", "path"]);
    let (code, test_modules) = without_test_code(&all);
    let modules = code
        .iter()
        .enumerate()
        .filter(|(_, t)| **t == "mod")
        .filter_map(|(i, _)| module_declared(&code[i..(i + 3).min(code.len())]))
        .map(str::to_owned)
        .collect();
    Scan {
        found: banned_names(&code),
        modules,
        test_modules,
        path_attr,
    }
}

/// Where module `name`, declared in `file`, lives.
fn module_file(file: &Path, name: &str) -> Option<PathBuf> {
    let dir = file.parent()?;
    let stem = file.file_stem()?.to_str()?;
    let base = if matches!(stem, "lib" | "main" | "mod") {
        dir.to_owned()
    } else {
        dir.join(stem)
    };
    [
        base.join(format!("{name}.rs")),
        base.join(name).join("mod.rs"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

/// Every `.rs` file below `dir`.
fn rust_files(dir: &Path, out: &mut BTreeSet<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.insert(path);
        }
    }
}

/// The scan of the crate: the names its non-test files use (`file: name`),
/// the files read, and the files found under `src/` that are neither read
/// nor declared test-only.
fn scan_crate(src: &Path) -> (Vec<String>, BTreeSet<PathBuf>, Vec<PathBuf>) {
    let mut found = Vec::new();
    let mut read = BTreeSet::new();
    let mut test_only = BTreeSet::new();
    let mut todo = vec![src.join("lib.rs")];
    while let Some(file) = todo.pop() {
        let text = fs::read_to_string(&file).unwrap();
        let shown = file
            .strip_prefix(src)
            .unwrap_or(&file)
            .display()
            .to_string();
        let s = scan(&text);
        if s.path_attr {
            found.push(format!(
                "{shown}: a #[path] attribute (the scan does not follow it)"
            ));
        }
        found.extend(s.found.iter().map(|n| format!("{shown}: {n}")));
        for m in s.modules {
            match module_file(&file, &m) {
                Some(p) => todo.push(p),
                None => found.push(format!("{shown}: module {m} has no file")),
            }
        }
        for m in s.test_modules {
            test_only.extend(module_file(&file, &m));
        }
        read.insert(file);
    }
    let mut all = BTreeSet::new();
    rust_files(src, &mut all);
    // A test-only module's own children are test-only too.
    let under_test = |p: &PathBuf| {
        test_only.iter().any(|t| {
            let dir = t.with_extension("");
            p == t || p.starts_with(&dir)
        })
    };
    let unread = all
        .into_iter()
        .filter(|p| !read.contains(p) && !under_test(p))
        .collect();
    (found, read, unread)
}

/// What an attribute says about the test build.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TestCfg {
    /// Names no test build.
    None,
    /// `cfg` with a predicate that holds only in a test build (`test`,
    /// `all(test, …)`): what it stands on is test code.
    TestOnly,
    /// Any other `cfg` that names `test` (`not(test)`, `any(test, …)`):
    /// production code that differs under test.
    Differs,
    /// `cfg_attr(test, …)`: what it stands on is production code.
    Attr,
}

/// What the attribute tokens `attr` (inside `#[…]`) say about the test build.
fn test_cfg(attr: &[&str]) -> TestCfg {
    match attr {
        ["cfg", "(", pred @ .., ")"] if implies_test(pred) => TestCfg::TestOnly,
        ["cfg", ..] if attr.contains(&"test") => TestCfg::Differs,
        ["cfg_attr", ..] if attr.contains(&"test") => TestCfg::Attr,
        _ => TestCfg::None,
    }
}

/// Whether the `cfg` predicate `pred` holds only in a test build.
fn implies_test(pred: &[&str]) -> bool {
    match pred {
        ["test"] => true,
        ["all", "(", inner @ .., ")"] => cfg_args(inner).into_iter().any(implies_test),
        ["any", "(", inner @ .., ")"] => {
            let args = cfg_args(inner);
            !args.is_empty() && args.into_iter().all(implies_test)
        }
        _ => false,
    }
}

/// The comma-separated predicates of a `cfg` list.
fn cfg_args<'a, 'b>(t: &'b [&'a str]) -> Vec<&'b [&'a str]> {
    let mut args = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < t.len() {
        match t[i] {
            "(" | "[" | "{" => i = block_end(t, i),
            "," => {
                args.push(&t[start..i]);
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < t.len() {
        args.push(&t[start..]);
    }
    args
}

/// The name of the item, field or variant that starts at `i`: the word
/// after its keyword, else its first word.
fn item_name<'a>(t: &[&'a str], i: usize) -> &'a str {
    const KEYWORDS: [&str; 9] = [
        "fn", "struct", "enum", "mod", "trait", "type", "const", "static", "union",
    ];
    let end = item_end(t, i);
    t[i..end]
        .iter()
        .position(|w| KEYWORDS.contains(w))
        .and_then(|k| t.get(i + k + 1))
        .or_else(|| {
            t[i..end]
                .iter()
                .find(|w| !matches!(**w, "pub" | "(" | ")" | "crate" | "super"))
        })
        .copied()
        .unwrap_or("?")
}

/// The test hooks in `src`'s production code, one entry per hook, in order:
/// in a function's body, a test-only attribute, `cfg_attr(test, …)` or a
/// `cfg!` that names `test` (the function's name); outside every body, a
/// `cfg` that names `test` without making the item test-only, such as
/// `not(test)` (`item <name>`). A test-only item outside every body (a
/// module, an `impl`, a function, a field, a variant) is skipped whole; an
/// item under `cfg_attr(test, …)` is production and is read.
fn test_hooks_in_functions(src: &str) -> Vec<String> {
    let t = tokens(src);
    let ident = |s: &str| s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
    let mut found = Vec::new();
    // One entry per open brace: the function whose body it is in, if any.
    let mut open: Vec<Option<&str>> = Vec::new();
    // A function whose body opens at the next `{`.
    let mut body_of: Option<&str> = None;
    let mut i = 0;
    while i < t.len() {
        let in_fn = open.last().copied().flatten();
        match t[i] {
            "#" if t.get(i + 1) == Some(&"[") => {
                let end = block_end(&t, i + 1);
                let attr = &t[(i + 2).min(end)..end.saturating_sub(1).max(i + 2)];
                i = end;
                match (test_cfg(attr), in_fn) {
                    (TestCfg::None, _) | (TestCfg::Attr, None) => {}
                    (_, Some(f)) => found.push(f.to_owned()),
                    (TestCfg::TestOnly, None) => i = item_end(&t, skip_attributes(&t, i)),
                    (TestCfg::Differs, None) => {
                        let name = item_name(&t, skip_attributes(&t, i));
                        found.push(format!("item {name}"));
                    }
                }
            }
            "cfg" if t.get(i + 1) == Some(&"!") && t.get(i + 2) == Some(&"(") => {
                let end = block_end(&t, i + 2);
                if let Some(f) = in_fn
                    && t[i + 2..end].contains(&"test")
                {
                    found.push(f.to_owned());
                }
                i = end;
            }
            "fn" if t.get(i + 1).is_some_and(|n| ident(n)) => {
                // The body is the first `{` after the signature; a `;` there
                // ends a declaration with none.
                let mut k = i + 2;
                while k < t.len() && !matches!(t[k], "{" | ";") {
                    k = if matches!(t[k], "(" | "[") {
                        block_end(&t, k)
                    } else {
                        k + 1
                    };
                }
                if t.get(k) == Some(&"{") {
                    body_of = Some(t[i + 1]);
                }
                i = k;
            }
            "{" => {
                open.push(body_of.take().or(in_fn));
                i += 1;
            }
            "}" => {
                open.pop();
                i += 1;
            }
            _ => i += 1,
        }
    }
    found
}

#[test]
fn production_functions_carry_no_test_hooks() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (_, read, _) = scan_crate(&src);
    let mut found = Vec::new();
    let mut files = 0;
    for file in &read {
        let shown = file.strip_prefix(&src).unwrap_or(file);
        let shown = shown.to_string_lossy().replace('\\', "/");
        if shown != "app.rs" && !shown.starts_with("app/") {
            continue;
        }
        files += 1;
        let hooks = test_hooks_in_functions(&fs::read_to_string(file).unwrap());
        let mut fns: Vec<&str> = hooks.iter().map(String::as_str).collect();
        fns.dedup();
        for f in fns {
            let n = hooks.iter().filter(|h| *h == f).count();
            found.push(format!("{shown}: {f} ({n})"));
        }
    }
    assert!(
        files >= 30,
        "read {files} window files, want at least 30: the module tree was lost"
    );
    assert!(
        found.is_empty(),
        "test hooks in production code (test through the real path instead):\n{}",
        found.join("\n")
    );
}

#[test]
fn the_hook_finder_sees_every_test_attribute_in_a_body() {
    let mut wrong = Vec::new();
    for (src, want) in [
        ("fn f() {\n    #[cfg(test)]\n    g();\n}", &["f"][..]),
        (
            "fn f() {\n    #[cfg(test)]\n    {\n        g();\n    }\n}",
            &["f"],
        ),
        (
            "fn new() -> Self {\n    Self {\n        a: 1,\n        #[cfg(test)]\n        r: R::default(),\n    }\n}",
            &["new"],
        ),
        (
            "fn f(m: M) {\n    match m {\n        M::A => {}\n        #[cfg(test)]\n        M::T => {}\n    }\n}",
            &["f"],
        ),
        ("fn f() {\n    #[cfg(not(test))]\n    g();\n}", &["f"]),
        (
            "fn f() {\n    #[cfg_attr(test, allow(x))]\n    let a = 1;\n}",
            &["f"],
        ),
        // A method in an impl, and a closure inside it.
        (
            "impl A {\n    pub(super) fn send(&self) {\n        let c = || {\n            #[cfg(test)]\n            g();\n        };\n    }\n}",
            &["send"],
        ),
        // A signature with brackets before its body.
        (
            "fn f(a: [u8; 3]) -> Vec<u8> {\n    #[cfg(test)]\n    g();\n    vec![]\n}",
            &["f"],
        ),
        // The code after a test-only item is still read.
        (
            "#[cfg(test)]\nfn t() { #[cfg(test)] g(); }\nfn f() { #[cfg(test)] g(); }",
            &["f"],
        ),
        // A runtime check of the test build.
        (
            "fn f() {\n    if cfg!(test) {\n        g();\n    }\n}",
            &["f"],
        ),
        (
            "fn f() -> bool {\n    cfg!(any(test, debug_assertions))\n}",
            &["f"],
        ),
        // An item only a build without tests has, or one a test build may
        // lack: production code that differs under test.
        ("#[cfg(not(test))]\nfn f() {}", &["item f"]),
        (
            "struct S {\n    #[cfg(not(test))]\n    a: u8,\n}",
            &["item a"],
        ),
        ("#[cfg(any(test, feature = \"x\"))]\nfn f() {}", &["item f"]),
        // An item under `cfg_attr(test, …)` is production: read inside it.
        (
            "#[cfg_attr(test, allow(dead_code))]\nfn f() {\n    #[cfg(test)]\n    g();\n}",
            &["f"],
        ),
        (
            "#[cfg_attr(test, derive(Debug))]\nimpl A {\n    fn f() {\n        if cfg!(test) {}\n    }\n}",
            &["f"],
        ),
    ] {
        let got = test_hooks_in_functions(src);
        if got != want {
            wrong.push(format!("{src:?}: got {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_hook_finder_passes_whole_test_items() {
    let mut wrong = Vec::new();
    for src in [
        "#[cfg(test)]\nmod tests;\nfn f() {}",
        "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn g() {\n        #[cfg(test)]\n        h();\n    }\n}",
        "#[cfg(test)]\nimpl A {\n    fn g() {\n        #[cfg(test)]\n        h();\n    }\n}",
        "impl A {\n    #[cfg(test)]\n    fn g(&self) -> usize {\n        1\n    }\n    fn f(&self) {}\n}",
        "struct S {\n    a: u8,\n    #[cfg(test)]\n    t: T,\n}",
        "enum Mode {\n    A,\n    #[cfg(test)]\n    Inline(Box<W>),\n    Off,\n}",
        "trait P {\n    fn f(&self);\n    #[cfg(test)]\n    fn t(&self) -> Option<u8> {\n        None\n    }\n}",
        // A string or comment that names the attribute is no attribute.
        "fn f() {\n    let s = \"#[cfg(test)]\";\n    // #[cfg(test)]\n}",
        "fn f() {\n    #[allow(clippy::x)]\n    g();\n}",
        // A positive test predicate makes the whole item test-only.
        "#[cfg(all(test, unix))]\nfn t() {\n    #[cfg(test)]\n    g();\n}",
        "#[cfg(any(test, test))]\nmod t {\n    fn g() {\n        if cfg!(test) {}\n    }\n}",
        // Other `cfg!` checks are not about tests.
        "fn f() -> bool {\n    cfg!(debug_assertions)\n}",
    ] {
        let got = test_hooks_in_functions(src);
        if !got.is_empty() {
            wrong.push(format!("{src:?}: got {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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
            "use jetty_config::{self as c, Settings};",
            &["jetty_config::<renamed>"],
        ),
        ("extern crate std as s;", &["std::<renamed>"]),
        (
            "use jetty_config as jc; jc::SettingsFile::start();",
            &["jetty_config::<renamed>"],
        ),
        (
            "use jetty_config::{Saved, Watcher};",
            &["jetty_config::Saved", "jetty_config::Watcher"],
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
        ("use jetty_config::*;", &["jetty_config::*"]),
        (
            "use jetty_config::{Settings, SettingsFile};",
            &["jetty_config::SettingsFile"],
        ),
        // A rename names the original.
        (
            "use jetty_config::{Settings, SettingsFile as F};",
            &["jetty_config::SettingsFile"],
        ),
        (
            "use jetty_config::io::write_settings as w;",
            &["jetty_config::io::write_settings"],
        ),
        (
            "use jetty_config::{load, watch_changes};",
            &["jetty_config::load", "jetty_config::watch_changes"],
        ),
        (
            "let l = jetty_config::load(p, &b);",
            &["jetty_config::load"],
        ),
        (
            "jetty_config::write_settings(p, &e)?;",
            &["jetty_config::write_settings"],
        ),
        (
            "let w = jetty_config::watch(p, b, f);",
            &["jetty_config::watch"],
        ),
        (
            "fn f(w: jetty_config::SettingsFile) {}",
            &["jetty_config::SettingsFile"],
        ),
        (
            "pub use jetty_config::io::Watcher;",
            &["jetty_config::io::Watcher"],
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
        "use jetty_config::{Settings, SettingEdit, FileRead, entry};",
        "use std::collections::HashMap; use std::time::Instant;",
        "let t = std::env::temp_dir();",
        "let s = jetty_config::Settings::default();",
        "extern crate std; use std::{self, collections::HashMap};",
        // Comments and strings name no code.
        "// use std::fs;\n/// [`jetty_config::load`]\nfn f() {}",
        "let s = \"std::fs::read and jetty_config::SettingsFile\";",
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

/// The names of the fields of `struct <name> { … }` in the tokens `t` (test
/// code already removed): each identifier followed by `:` at the struct's own
/// depth, after its opening brace, a comma, an attribute or a visibility.
fn struct_fields(t: &[&str], name: &str) -> Vec<String> {
    let Some(at) = t.windows(3).position(|w| w[0] == "struct" && w[1] == name) else {
        return Vec::new();
    };
    let Some(open) = t[at..].iter().position(|s| *s == "{").map(|k| at + k) else {
        return Vec::new();
    };
    let end = block_end(t, open);
    let mut fields = Vec::new();
    let mut i = open + 1;
    while i < end.saturating_sub(1) {
        match t[i] {
            "(" | "[" | "{" => i = block_end(t, i),
            s if t.get(i + 1) == Some(&":")
                && s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && matches!(t[i - 1], "{" | "," | "]" | "pub" | ")") =>
            {
                fields.push(s.to_owned());
                i += 2;
            }
            _ => i += 1,
        }
    }
    fields
}

/// The tokens of the `impl` blocks of type `name` in `t` (`impl name {…}`,
/// `impl Trait for name {…}`, with generics or a `where`): only there does
/// `self` mean a `name`, so another type's field of the same name (a
/// `RaiseUi`'s `focus`) is not one of `name`'s.
fn impl_bodies<'a>(t: &[&'a str], name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        if t[i] != "impl" {
            i += 1;
            continue;
        }
        let Some(open) = t[i..].iter().position(|s| *s == "{").map(|k| i + k) else {
            break;
        };
        let end = block_end(t, open);
        let head = &t[i + 1..open];
        let ty = head
            .iter()
            .position(|s| *s == "where")
            .unwrap_or(head.len());
        if head[..ty].last() == Some(&name) {
            out.extend_from_slice(&t[open..end]);
        }
        // An `impl` block, or the item whose `impl Trait` argument this was.
        i = end;
    }
    out
}

/// The index after the place that starts at `self` at `i` (`self.f`, then
/// `.name` steps that are not method calls and `[index]` steps).
fn place_end(t: &[&str], i: usize) -> usize {
    let mut j = i + 3;
    loop {
        if t.get(j) == Some(&".")
            && t.get(j + 1)
                .is_some_and(|n| n.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
            && t.get(j + 2) != Some(&"(")
            && t.get(j + 2) != Some(&"::")
        {
            j += 2;
        } else if t.get(j) == Some(&"[") {
            j = block_end(t, j);
        } else {
            return j;
        }
    }
}

/// Whether the tokens at `j`, right after a place, write it: `=` (not `==`
/// or `=>`), an operator assignment (`+=`, `<<=` and the like), or an
/// in-place write (`.take()`, `.replace(`, `.insert(`, `.get_or_insert(`,
/// `.get_or_insert_with(`).
fn assigns_at(t: &[&str], j: usize) -> bool {
    const OPS: [&str; 8] = ["+", "-", "*", "/", "%", "^", "&", "|"];
    const IN_PLACE: [&str; 5] = [
        "take",
        "replace",
        "insert",
        "get_or_insert",
        "get_or_insert_with",
    ];
    match (t.get(j), t.get(j + 1), t.get(j + 2)) {
        (Some(&"="), next, _) => !matches!(next, Some(&"=" | &">")),
        // `<<=`, `>>=`.
        (Some(shift @ (&"<" | &">")), Some(again), Some(&"=")) if shift == again => true,
        (Some(op), Some(&"="), next) => OPS.contains(op) && next != Some(&"="),
        (Some(&"."), Some(m), Some(&"(")) => IN_PLACE.contains(m),
        _ => false,
    }
}

/// The fields of `fields` that the tokens `t` assign (the forms plan 17's
/// Task 0 census counted): `self.f = …`, `self.f.x[i] = …`, an operator
/// assignment (`+=`, `-=`, `|=`, `<<=`, `>>=` and the like), an in-place
/// write on the place (`self.f.x.take()`, `.replace(`, `.insert(`,
/// `.get_or_insert(`, `.get_or_insert_with(`), or `mem::take`,
/// `mem::replace` or `mem::swap` of `&mut self.f…`. A take-and-put-back
/// buffer counts. NOT MEASURED: other method calls (`self.f.push(x)`), a
/// write through a method's result (`self.f.get_mut(k).unwrap().x = …`),
/// and a write through a binding (`let x = &mut self.f; x.y = …`): no
/// token scan can tell those from reads.
fn assigned_fields(t: &[&str], fields: &[String]) -> BTreeSet<String> {
    let field_at = |i: usize| -> Option<&str> {
        (t.get(i) == Some(&"self") && t.get(i + 1) == Some(&"."))
            .then(|| t.get(i + 2).copied())
            .flatten()
            .filter(|f| fields.iter().any(|x| x == f))
    };
    let mut found = BTreeSet::new();
    for i in 0..t.len() {
        if t[i] == "mem"
            && t.get(i + 1) == Some(&"::")
            && t.get(i + 2)
                .is_some_and(|f| matches!(*f, "take" | "replace" | "swap"))
            && t.get(i + 3) == Some(&"(")
        {
            let end = block_end(t, i + 3);
            for k in i + 4..end {
                if t[k - 2..k] == ["&", "mut"]
                    && let Some(f) = field_at(k)
                {
                    found.insert(f.to_owned());
                }
            }
            continue;
        }
        let Some(f) = field_at(i) else { continue };
        if assigns_at(t, place_end(t, i)) {
            found.insert(f.to_owned());
        }
    }
    found
}

/// Every `ClientApp` field is written from one file (#212): each has one
/// owner, a method in that file or a small type of its own, and every
/// other file calls it. The allow-list plan 17 shortened task by task is
/// gone with its last field.
#[test]
fn no_app_field_is_assigned_from_two_files() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let (_, read, _) = scan_crate(&src);
    let code = |file: &Path| {
        let text = fs::read_to_string(file).unwrap();
        let all = tokens(&text);
        let (kept, _) = without_test_code(&all);
        kept.into_iter().map(str::to_owned).collect::<Vec<String>>()
    };
    let app = code(&src.join("app.rs"));
    let app: Vec<&str> = app.iter().map(String::as_str).collect();
    let fields = struct_fields(&app, "ClientApp");
    assert!(
        fields.len() >= 60,
        "found {} ClientApp fields, want at least 60: the struct was not read",
        fields.len()
    );
    let mut writers: std::collections::BTreeMap<String, BTreeSet<String>> =
        std::collections::BTreeMap::new();
    let mut files = 0;
    let mut with_impls = 0;
    for file in &read {
        let shown = file.strip_prefix(&src).unwrap_or(file);
        let shown = shown.to_string_lossy().replace('\\', "/");
        if shown != "app.rs" && !shown.starts_with("app/") {
            continue;
        }
        files += 1;
        let toks = code(file);
        let toks: Vec<&str> = toks.iter().map(String::as_str).collect();
        let impls = impl_bodies(&toks, "ClientApp");
        if !impls.is_empty() {
            with_impls += 1;
        }
        for f in assigned_fields(&impls, &fields) {
            writers.entry(f).or_default().insert(shown.clone());
        }
    }
    assert!(
        files >= 30,
        "read {files} window files, want at least 30: the module tree was lost"
    );
    assert!(
        with_impls >= 30,
        "found ClientApp impls in {with_impls} window files, want at least 30: the impl finder \
         no longer matches the tree"
    );
    let shared: Vec<String> = writers
        .iter()
        .filter(|(_, files)| files.len() > 1)
        .map(|(f, files)| format!("{f}: {files:?}"))
        .collect();
    assert!(
        shared.is_empty(),
        "ClientApp fields assigned from more than one file (give each one owner):\n{}",
        shared.join("\n")
    );
}

/// The body of the first `fn <name>` in the tokens `t`, inside its braces.
fn fn_body<'a, 'b>(t: &'b [&'a str], name: &str) -> Option<&'b [&'a str]> {
    let at = t.windows(2).position(|w| w == ["fn", name])?;
    let open = at + t[at..].iter().position(|s| *s == "{")?;
    Some(&t[open + 1..block_end(t, open) - 1])
}

/// The places in `body` (a method's tokens) that name a part of a field
/// rather than the whole field: any `self.a.b…` (a field step after the
/// field), whether written, read or called on (`self.a.b.clear()`); a
/// write in place to `self.a[i]`; and a `&mut self.a…` taken anywhere but
/// as a whole field handed first to `mem::take`, `mem::replace` or
/// `mem::swap` (`let x = &mut self.a; x.b = …` writes `a`'s field through a
/// local). NOT MEASURED: a write through a method's result
/// (`self.a.get_mut(k)`) and a `ref mut` pattern.
fn component_fields(body: &[&str]) -> Vec<String> {
    let ident = |s: &&str| s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
    let mut found = Vec::new();
    for i in 0..body.len() {
        let place = |k: usize| {
            body.get(k) == Some(&"self")
                && body.get(k + 1) == Some(&".")
                && body.get(k + 2).is_some_and(ident)
        };
        if body[i..].starts_with(&["&", "mut"]) && place(i + 2) {
            let end = place_end(body, i + 2);
            let handed = i >= 4
                && body[i - 1] == "("
                && matches!(body[i - 2], "take" | "replace" | "swap")
                && body[i - 4..i - 2] == ["mem", "::"];
            if end > i + 5 || !handed {
                found.push(format!("&mut {}", body[i + 2..end].concat()));
            }
        } else if place(i) && (i == 0 || body[i - 1] != "mut") {
            let end = place_end(body, i);
            // A `.name` step among the place's steps (the others are `[…]`).
            let mut field_step = false;
            let mut j = i + 3;
            while j < end {
                if body[j] == "." {
                    field_step = true;
                    j += 2;
                } else {
                    j = block_end(body, j);
                }
            }
            if field_step || (end > i + 3 && assigns_at(body, end)) {
                found.push(body[i..end].concat());
            }
        }
    }
    found
}

#[test]
fn reset_names_no_component_field() {
    let mut wrong = Vec::new();
    for (src, want) in [
        // A component's field, written in place.
        (
            "fn reset(&mut self) { self.scratch.focus = false; }",
            &["self.scratch.focus"][..],
        ),
        (
            "fn reset(&mut self) { self.a.b[i] += 1; self.c[k] = v; self.d.e.take(); }",
            &["self.a.b[i]", "self.c[k]", "self.d.e"],
        ),
        // Through a local `&mut`: the field is the component's all the same.
        (
            "fn reset(&mut self) { let x = &mut self.a; x.b = 1; }",
            &["&mut self.a"],
        ),
        (
            "fn reset(&mut self) { if let Some(x) = &mut self.a.b { x.c = 1; } }",
            &["&mut self.a.b"],
        ),
        (
            "fn reset(&mut self) { let p = std::mem::take(&mut self.a.b); }",
            &["&mut self.a.b"],
        ),
        // A component's field named at all: read, called on or borrowed.
        (
            "fn reset(&mut self) { self.a.b.clear(); let n = self.c.d; f(&self.e.g.h); }",
            &["self.a.b", "self.c.d", "self.e.g.h"],
        ),
        (
            "fn reset(&mut self) { if self.a.b.is_some() { self.c[k].d.e(); } }",
            &["self.a.b", "self.c[k].d"],
        ),
        // Whole fields, method calls and a whole field taken: none.
        (
            "fn reset(&mut self) { self.a = A::default(); self.b.clear(); self.n += 1; \
             let e = std::mem::take(&mut self.p).end(); self.q.reset(); \
             self.r.extend(self.m.reset()); self.f(E { sep: None, ..e }); \
             if !self.mode.is_on() { self.end(); } self.o = None; let v = self.c[k]; }",
            &[],
        ),
    ] {
        let t = tokens(src);
        let body = fn_body(&t, "reset").unwrap_or_default();
        let got = component_fields(body);
        if got != want {
            wrong.push(format!("{src:?}: got {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // The window's own `reset`.
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app/session.rs");
    let text = fs::read_to_string(&file).unwrap();
    let all = tokens(&text);
    let (code, _) = without_test_code(&all);
    let body = fn_body(&code, "reset").expect("app/session.rs has `fn reset`");
    assert!(
        body.len() > 50,
        "reset's body is {} tokens: the function was not read",
        body.len()
    );
    let writes = component_fields(body);
    assert!(
        writes.is_empty(),
        "reset names part of a field (replace the whole field or call its owner's method): {writes:?}"
    );
}

#[test]
fn the_write_finder_reads_only_the_apps_impls() {
    let fields: Vec<String> = ["focus", "empty", "a"].map(str::to_owned).to_vec();
    let found = |src: &str| -> Vec<String> {
        let t = tokens(src);
        assigned_fields(&impl_bodies(&t, "ClientApp"), &fields)
            .into_iter()
            .collect()
    };
    let mut wrong = Vec::new();
    for (src, want) in [
        // `self` is a ClientApp in its own impls, inherent or of a trait.
        (
            "impl ClientApp { fn f(&mut self) { self.focus = s; } }",
            &["focus"][..],
        ),
        (
            "impl eframe::App for ClientApp { fn f(&mut self) { self.a = 1; } }",
            &["a"],
        ),
        (
            "impl<T> Tr<T> for ClientApp where T: Copy { fn f(&mut self) { self.a = 1; } }",
            &["a"],
        ),
        // Another type's field of the same name is that type's.
        (
            "impl RaiseUi { fn reset(&mut self) { self.focus = F::default(); } }",
            &[],
        ),
        (
            "impl EmptyWindow { fn f(&mut self) -> bool { std::mem::take(&mut self.empty) } }",
            &[],
        ),
        (
            "impl Tr for Vec<ClientApp> { fn f(&mut self) { self.a = 1; } }",
            &[],
        ),
        // A free function's body is no impl's, even one that takes an `impl`.
        (
            "fn g(f: impl FnOnce(&mut ClientApp)) { self.a = 1; }\nimpl ClientApp { fn f(&mut self) { self.empty = e; } }",
            &["empty"],
        ),
    ] {
        let want: Vec<String> = want.iter().map(|s| (*s).to_owned()).collect();
        let got = found(src);
        if got != want {
            wrong.push(format!("{src:?}: got {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_write_finder_tells_a_field_from_its_prefix() {
    let fields: Vec<String> = ["focus", "focused", "events", "a", "b", "terms", "n"]
        .map(str::to_owned)
        .to_vec();
    let found = |src: &str| -> Vec<String> {
        let t = tokens(src);
        assigned_fields(&t, &fields).into_iter().collect()
    };
    let mut wrong = Vec::new();
    for (src, want) in [
        // A field whose name is a prefix of another's.
        (
            "fn f(&mut self) { self.focused = Some(t); }",
            &["focused"][..],
        ),
        ("fn f(&mut self) { self.focus = s; }", &["focus"]),
        ("fn f(&mut self) { self.focus.window = true; }", &["focus"]),
        // Operator assignments, an index and a deref.
        ("fn f(&mut self) { self.a += 1; self.b |= x; }", &["a", "b"]),
        ("fn f(&mut self) { self.n -= 1; }", &["n"]),
        ("fn f(&mut self) { self.terms[&t] = v; }", &["terms"]),
        ("fn f(&mut self) { *self.n = 1; }", &["n"]),
        ("fn f(&mut self) { self.focus.0 = 1; }", &["focus"]),
        // A take-and-put-back buffer, and a swap of two fields.
        (
            "fn f(&mut self) { let e = std::mem::take(&mut self.events); self.events = e; }",
            &["events"],
        ),
        (
            "fn f(&mut self) { mem::swap(&mut self.a, &mut self.b); }",
            &["a", "b"],
        ),
        (
            "fn f(&mut self) { let o = mem::replace(&mut self.focused, None); }",
            &["focused"],
        ),
        // The census's in-place writes: take, replace, insert, get-or-insert.
        (
            "fn f(&mut self) { self.terms.insert(t, v); self.focus.take(); }",
            &["focus", "terms"],
        ),
        ("fn f(&mut self) { let o = self.a.x.replace(1); }", &["a"]),
        ("fn f(&mut self) { self.n.get_or_insert(1); }", &["n"]),
        ("fn f(&mut self) { self.b.get_or_insert_with(g); }", &["b"]),
        (
            "fn f(&mut self) { if let Some(d) = self.focused.take() {} }",
            &["focused"],
        ),
        // Shifts.
        (
            "fn f(&mut self) { self.a <<= 1; self.b >>= 2; }",
            &["a", "b"],
        ),
        // Reads, comparisons and other method calls are not assignments.
        ("fn f(&self) -> bool { self.focused == Some(t) }", &[]),
        (
            "fn f(&self) -> bool { self.a != 1 && self.b <= 2 && self.n >= 3 }",
            &[],
        ),
        ("fn f(&self) -> bool { self.a < b && self.b > c }", &[]),
        (
            "fn f(&mut self) { self.terms.push(t); self.a.taken(); }",
            &[],
        ),
        // NOT MEASURED: a write through a method's result or a binding.
        (
            "fn f(&mut self) { self.terms.get_mut(&t).unwrap().x = 1; }",
            &[],
        ),
        ("fn f(&mut self) { let x = &mut self.a; x.y = 1; }", &[]),
        (
            "fn f(&mut self) { match self.a { A => {} } let g = |x| self.b == x; }",
            &[],
        ),
        (
            "fn f(&mut self) { other.focused = Some(t); self.other = 1; }",
            &[],
        ),
    ] {
        let want: Vec<String> = want.iter().map(|s| (*s).to_owned()).collect();
        let got = found(src);
        if got != want {
            wrong.push(format!("{src:?}: got {got:?}, want {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // The struct's own fields, past generics, attributes and visibility.
    let t = tokens(
        "pub struct ClientApp {\n    a: HashMap<TerminalId, (u8, u16)>,\n    /// Doc.\n    #[allow(x)]\n    pub(crate) focus: Box<dyn Fn(u8) -> u8 + Send>,\n    focused: Option<[u8; 3]>,\n}",
    );
    assert_eq!(struct_fields(&t, "ClientApp"), ["a", "focus", "focused"]);
}

/// The directory whose parent modules the docs scan skips: plan 18 rewrites
/// the overview's docs (#217), so a doc line written now would be rewritten.
const DOCS_SKIPPED_DIR: &str = "overview";

/// The modules `src` declares with `mod name;` (test-only ones too) whose
/// name does not appear in backticks in its `//!` docs. A child named exactly
/// `tests` is exempt: every parent has one and its docs need not say so.
fn undocumented_modules(src: &str) -> Vec<String> {
    let docs: String = src
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("//!"))
        .collect::<Vec<_>>()
        .join("\n");
    let s = scan(src);
    s.modules
        .into_iter()
        .chain(s.test_modules)
        .filter(|m| m != "tests" && !docs.contains(&format!("`{m}`")))
        .collect()
}

#[test]
fn the_module_docs_name_every_module() {
    // The finder: a plain, a `pub`, a `#[cfg(test)]` module, and a name that
    // only a longer word contains do not pass for a documented one; a child
    // named exactly `tests` is exempt.
    let src = "//! Holds `a` and `bb` and `tests_b`.\nmod a;\npub mod b;\nmod bb;\n#[cfg(test)]\nmod tests;\n";
    assert_eq!(undocumented_modules(src), ["b"]);
    assert_eq!(
        undocumented_modules("//! `a`\n#[cfg(test)]\npub(crate) mod a;"),
        Vec::<String>::new()
    );
    // A nested parent: a test file that declares a module.
    assert_eq!(
        undocumented_modules("//! Tests.\nmod save_after_close;\n"),
        ["save_after_close"]
    );
    // A test-only module that is not named `tests` counts.
    assert_eq!(
        undocumented_modules("//! Tests.\n#[cfg(test)]\nmod overlay_tests;\n"),
        ["overlay_tests"]
    );
    // The real lists: every parent module under `src/`, test files too.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = BTreeSet::new();
    rust_files(&root, &mut files);
    let mut wrong = Vec::new();
    for file in &files {
        let shown = file.strip_prefix(&root).unwrap_or(file);
        if shown.starts_with(DOCS_SKIPPED_DIR) {
            continue;
        }
        let src = fs::read_to_string(file).expect("a source file reads");
        let missing = undocumented_modules(&src);
        if !missing.is_empty() {
            wrong.push(format!("{}: {missing:?}", shown.display()));
        }
    }
    assert!(
        wrong.is_empty(),
        "these files' `//!` docs miss modules they declare:\n{}",
        wrong.join("\n")
    );
}
