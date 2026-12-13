//! The module-docs scan: every file under `src/` (test-only ones too) names
//! each module it declares in backticks in its `//!` docs.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use super::{rust_files, scan};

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
