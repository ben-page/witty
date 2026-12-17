//! The crate's layering rule (standards §1.1, ADR-0053): the UI does no
//! file or process I/O and starts no settings thread. Config and client
//! state reach it through injected ports (`SettingsPort`, `FileReader`,
//! `ClientStateStore`); `apps/client` builds the adapters.
//!
//! This file holds what the scans share: the token reader, the removal of
//! test code, and the walk of the crate. The scans are its children:
//! `io` (no file or process I/O), `hooks` (the window's production functions
//! carry no test hooks), `fields` (no `ClientApp` field is written from two
//! files), `reset` (the window's `reset` names no part of a component's
//! field) and `module_docs` (each module a file declares is named in its
//! `//!` docs).
//!
//! The walk reads the crate's non-test code: from `lib.rs` it follows each
//! `mod name;` that is not under `#[cfg(test)]`, and drops every item,
//! field, statement or block that is. A test-only module's children (these
//! included) are test-only, so no scan reads its own sample strings as code.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

mod fields;
mod hooks;
mod io;
mod module_docs;
mod reset;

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
        found: io::banned_names(&code),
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
