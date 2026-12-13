//! The hook scan: the window's production functions carry no test hooks
//! ([`production_functions_carry_no_test_hooks`]). Tests drive the window
//! through the same `send`, `drain` and `handle` it runs, over an in-memory
//! connection, so no function body holds a `#[cfg(test)]` statement or a
//! `cfg!(test)`, and no production item is `#[cfg(not(test))]`.

use std::fs;
use std::path::Path;

use super::{block_end, item_end, scan_crate, skip_attributes, tokens};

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
