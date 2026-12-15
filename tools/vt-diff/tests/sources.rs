//! The corpus's quotes of this repository: every repo file a case or corpus comment names exists, and every quote a
//! case's `sources` takes from a repo file (the double-quoted text after its path, up to the next repo path) is in
//! that file, and in the section a `§` names. A ruling that quotes a doc keeps its source only while the doc still
//! says it.
//!
//! Docs are compiled in, so a change to one runs the gate (`COMPILED_DOCS` in `scripts/land.sh`); code is read from
//! the checkout, as any change to it runs the gate. A path after `<sha>:` (a `git show` of a retired file) is a
//! snapshot and is not checked. Bound: only double-quoted text is checked, and a quote is attributed to the nearest
//! repo path before it, so an entry quoting a repo file and then an outside source is reported: split it.

use std::path::{Path, PathBuf};

use vt_diff::spec::load_dir;

/// Every doc a corpus case may quote, compiled in.
const DOCS: &[(&str, &str)] = &[
    (
        "docs/engineering/vt-inventory.md",
        vt_diff::inventory::INVENTORY,
    ),
    (
        "docs/engineering/jetty-vt/principles.md",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/engineering/jetty-vt/principles.md"
        )),
    ),
    (
        "docs/engineering/jetty-vt/queries.md",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/engineering/jetty-vt/queries.md"
        )),
    ),
    (
        "docs/engineering/jetty-vt/storage.md",
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/engineering/jetty-vt/storage.md"
        )),
    ),
];

/// Where a repo path may start: the top-level directories a citation names.
const ROOTS: &[&str] = &["docs/", "crates/", "tools/", "apps/", "scripts/"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus")
}

/// The repo paths in `text`, as (start, end) byte ranges. A path starts at a [`ROOTS`] entry at the start of the text
/// or after whitespace, `(` or a backtick (so not inside a URL, nor after a `<sha>:`), and runs over path
/// characters, a trailing `.` excluded.
fn repo_paths(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    for (i, _) in text.char_indices() {
        let after_boundary = text[..i]
            .chars()
            .next_back()
            .is_none_or(|c| c.is_whitespace() || c == '(' || c == '`');
        if !after_boundary || !ROOTS.iter().any(|r| text[i..].starts_with(r)) {
            continue;
        }
        let len = text[i..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || "_./-".contains(c)))
            .unwrap_or(text.len() - i);
        let path = text[i..i + len].trim_end_matches('.');
        found.push((i, i + path.len()));
    }
    found
}

/// One repo file a source cites: its path, the section a `§` after it names, and the double-quoted text up to the
/// next repo path.
#[derive(Debug, PartialEq, Eq)]
struct Cited<'a> {
    path: &'a str,
    section: Option<&'a str>,
    quotes: Vec<&'a str>,
}

fn citations(source: &str) -> Vec<Cited<'_>> {
    let paths = repo_paths(source);
    paths
        .iter()
        .enumerate()
        .map(|(n, &(start, end))| {
            let rest_end = paths.get(n + 1).map_or(source.len(), |p| p.0);
            let rest = &source[end..rest_end];
            let section = rest.trim_start().strip_prefix("§ ").map(|s| {
                let stop = s.find([')', ',', ':']).unwrap_or(s.len());
                s[..stop].trim()
            });
            let quotes = rest.split('"').skip(1).step_by(2).collect();
            Cited {
                path: &source[start..end],
                section,
                quotes,
            }
        })
        .collect()
}

/// Text as a quote is compared: `**` dropped, whitespace runs one space, and for Rust the comment markers that start
/// each line dropped.
fn normalized(text: &str, rust: bool) -> String {
    let lines = text.lines().map(|l| {
        let l = l.trim_start();
        if rust {
            ["//!", "///", "//"]
                .iter()
                .find_map(|m| l.strip_prefix(m))
                .unwrap_or(l)
        } else {
            l
        }
    });
    lines
        .collect::<Vec<_>>()
        .join(" ")
        .replace("**", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The part of a markdown doc under the first heading whose text starts with the whole words of `section`, up to the
/// next heading of the same or a higher level; `None` when no heading matches.
fn section_of<'a>(doc: &'a str, section: &str) -> Option<&'a str> {
    let level = |line: &str| line.chars().take_while(|&c| c == '#').count();
    let names = |heading: &str| {
        heading
            .strip_prefix(section)
            .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
    };
    let mut offset = 0;
    let mut start = None;
    for line in doc.split_inclusive('\n') {
        let n = level(line);
        if n > 0 && line[n..].starts_with(' ') {
            match start {
                None if names(line[n..].trim()) => start = Some((offset, n)),
                Some((s, at)) if n <= at => return Some(&doc[s..offset]),
                _ => {}
            }
        }
        offset += line.len();
    }
    start.map(|(s, _)| &doc[s..])
}

fn text_of(path: &str) -> Result<String, String> {
    if path.starts_with("docs/") {
        DOCS.iter()
            .find(|(p, _)| *p == path)
            .map(|(_, text)| (*text).to_owned())
            .ok_or_else(|| {
                "cites a doc this test does not compile in: add it to DOCS and COMPILED_DOCS"
                    .to_owned()
            })
    } else {
        std::fs::read_to_string(repo_root().join(path)).map_err(|e| format!("cannot be read: {e}"))
    }
}

/// What is wrong with one source: each cited file that is missing, section that is absent and quote not found.
fn problems_in_source(source: &str) -> Vec<String> {
    let mut problems = Vec::new();
    for cited in citations(source) {
        let text = match text_of(cited.path) {
            Ok(text) => text,
            Err(why) => {
                problems.push(format!("{}: {why}", cited.path));
                continue;
            }
        };
        let haystack = match cited.section.map(|s| (s, section_of(&text, s))) {
            None => &text,
            Some((_, Some(part))) => part,
            Some((section, None)) => {
                problems.push(format!("{} has no section \"{section}\"", cited.path));
                continue;
            }
        };
        let rust = Path::new(cited.path).extension().is_some_and(|e| e == "rs");
        let haystack = normalized(haystack, rust);
        for quote in cited.quotes {
            let wanted = normalized(quote, false);
            if wanted.is_empty() || !haystack.contains(&wanted) {
                let place = cited.section.map_or(String::new(), |s| format!(" § {s}"));
                problems.push(format!("{}{place} does not say \"{quote}\"", cited.path));
            }
        }
    }
    problems
}

#[test]
fn corpus_quotes_of_repo_files_are_in_those_files() -> anyhow::Result<()> {
    let mut problems = Vec::new();
    for case in load_dir(&corpus_dir())? {
        for source in &case.sources {
            problems.extend(
                problems_in_source(source)
                    .into_iter()
                    .map(|p| format!("{}: {p}", case.name)),
            );
        }
    }
    assert!(
        problems.is_empty(),
        "{} stale quote(s):\n  {}",
        problems.len(),
        problems.join("\n  ")
    );
    Ok(())
}

#[test]
fn every_repo_path_the_corpus_names_exists() -> anyhow::Result<()> {
    let mut missing = Vec::new();
    for entry in std::fs::read_dir(corpus_dir())? {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "toml") {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        for (start, end) in repo_paths(&text) {
            let named = &text[start..end];
            if !repo_root().join(named).exists() {
                missing.push(format!("{}: {named}", path.display()));
            }
        }
    }
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "repo paths that do not exist:\n  {}",
        missing.join("\n  ")
    );
    Ok(())
}

#[test]
fn a_citation_takes_its_path_section_and_quotes() {
    let source = "jetty-vt ruling principles (docs/a.md § Scope and rules), principle 3: \"One.\"; \
                  code crates/b/src/c.rs, Size: \"Two.\" and \"Three.\"";
    assert_eq!(
        citations(source),
        vec![
            Cited {
                path: "docs/a.md",
                section: Some("Scope and rules"),
                quotes: vec!["One."]
            },
            Cited {
                path: "crates/b/src/c.rs",
                section: None,
                quotes: vec!["Two.", "Three."]
            },
        ]
    );
}

#[test]
fn a_snapshot_or_url_path_is_not_a_repo_path() {
    let source = "retired design (git show 68540ac:docs/x.md), Foo: \"q\"; Ghostty \
                  (https://github.com/ghostty-org/ghostty/tools/y.zig): \"r\"";
    assert_eq!(citations(source), vec![]);
}

#[test]
fn a_section_runs_to_the_next_heading_at_its_level() {
    let doc = "# T\n\n## Storage: rows\n\nA.\n\n### Sub\n\nB.\n\n## Queries\n\nC.\n";
    assert_eq!(
        section_of(doc, "Storage"),
        Some("## Storage: rows\n\nA.\n\n### Sub\n\nB.\n\n")
    );
    assert_eq!(section_of(doc, "Queries"), Some("## Queries\n\nC.\n"));
    assert_eq!(section_of(doc, "Parser"), None);
    assert_eq!(section_of(doc, "Stor"), None, "a cut word names no section");
}

#[test]
fn an_empty_quote_is_a_problem() {
    for source in [
        "crates/jetty-vt/src/lib.rs: \"",
        "crates/jetty-vt/src/lib.rs: \"\"",
    ] {
        assert_eq!(problems_in_source(source).len(), 1, "{source}");
    }
}

#[test]
fn quotes_compare_across_line_breaks_bold_and_rust_comments() {
    assert_eq!(
        normalized("**Where xterm** has\n  a defect", false),
        "Where xterm has a defect"
    );
    assert_eq!(
        normalized("/// A terminal size\n    /// in cells.", true),
        "A terminal size in cells."
    );
}
