//! The conformance corpus: its cases name inventory keys, and witty-vt fails exactly the cases
//! `known-failures.toml` lists. The reference engines' known failures are `tools/vt-reference`'s.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use vt_diff::conformance::{
    EngineUnderTest, load_not_engine, problems, problems_in, run, uncovered_v1,
};
use vt_diff::engine::WittyVtUnderTest;
use vt_diff::inventory::{INVENTORY, Row, Tier, parse};
use vt_diff::spec::{KNOWN_FAILURES_FILE, NOT_ENGINE_FILE, SpecCase, load_dir};

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus")
}

fn corpus() -> Result<Vec<SpecCase>, vt_diff::Error> {
    load_dir(&corpus_dir())
}

#[test]
fn corpus_loads() -> anyhow::Result<()> {
    // The loader checks names, principle, sources and expectations; the other two tests pin
    // which cases there are.
    assert!(!corpus()?.is_empty(), "the corpus has no cases");
    Ok(())
}

#[test]
fn covers_name_inventory_keys() -> anyhow::Result<()> {
    let rows = parse(INVENTORY)?;
    let keys: BTreeSet<_> = rows.iter().flat_map(Row::coverage_keys).collect();
    let unknown: Vec<String> = corpus()?
        .iter()
        .flat_map(|c| {
            c.covers
                .iter()
                .filter(|k| !keys.contains(k.as_str()))
                .map(|k| format!("{}: {k}", c.name))
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        unknown.is_empty(),
        "covers entries that are not inventory keys:\n  {}",
        unknown.join("\n  ")
    );
    Ok(())
}

fn witty_vt() -> Vec<Box<dyn EngineUnderTest>> {
    vec![Box::new(WittyVtUnderTest)]
}

#[test]
fn failures_match_known_failures() -> anyhow::Result<()> {
    let problems = problems(&corpus_dir(), &witty_vt())?;
    assert!(
        problems.is_empty(),
        "{} problem(s):\n  {}",
        problems.len(),
        problems.join("\n  ")
    );
    Ok(())
}

/// A temporary directory removed when dropped, so a failing assertion leaves nothing behind.
struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const FAILING_CASE: &str = r#"
[[case]]
name = "wrong_screen"
covers = ["`CSI 1 J`"]
size = [5, 2]
steps = [ { bytes = 'ab' } ]
principle = 1
sources = ["s"]
[case.expect]
screen = ["XX", ""]
"#;

#[test]
fn problems_reports_an_unexcused_failure() -> anyhow::Result<()> {
    let guard =
        TempDir(std::env::temp_dir().join(format!("vt-diff-problems-{}", std::process::id())));
    std::fs::create_dir_all(&guard.0)?;
    std::fs::write(guard.0.join("case.toml"), FAILING_CASE)?;
    std::fs::write(guard.0.join(KNOWN_FAILURES_FILE), "")?;
    let found = problems(&guard.0, &witty_vt())?;
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("unexpected failure: witty-vt wrong_screen"),
        "{found:?}"
    );
    std::fs::write(
        guard.0.join(KNOWN_FAILURES_FILE),
        "[[failure]]\nengine = \"witty-vt\"\ncase = \"wrong_screen\"\nreason = \"r\"\n\
         mismatches = [\"screen row 0: expected \\\"XX\\\" got \\\"ab\\\"\"]\n",
    )?;
    let found = problems(&guard.0, &witty_vt())?;
    assert!(found.is_empty(), "{found:?}");
    Ok(())
}

#[test]
fn problems_in_results_already_run_are_the_problems() -> anyhow::Result<()> {
    let guard =
        TempDir(std::env::temp_dir().join(format!("vt-diff-problems-in-{}", std::process::id())));
    std::fs::create_dir_all(&guard.0)?;
    std::fs::write(guard.0.join("case.toml"), FAILING_CASE)?;
    std::fs::write(guard.0.join(KNOWN_FAILURES_FILE), "")?;
    let engines = witty_vt();
    let results = run(&load_dir(&guard.0)?, &engines);
    let found = problems_in(&guard.0, &results, &["witty-vt"])?;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found, problems(&guard.0, &engines)?);
    Ok(())
}

fn not_engine() -> anyhow::Result<Vec<String>> {
    let text = std::fs::read_to_string(corpus_dir().join(NOT_ENGINE_FILE))?;
    Ok(load_not_engine(&text)?)
}

#[test]
fn crlf_leaves_vt_and_ff_uncovered() -> anyhow::Result<()> {
    let rows: Vec<_> = parse(INVENTORY)?
        .into_iter()
        .filter(|r| r.key == "`LF` · `VT` · `FF`")
        .collect();
    let mut cases = corpus()?;
    cases.retain(|c| c.name == "print_crlf");
    assert_eq!(uncovered_v1(&rows, &cases, &[]), ["`VT`", "`FF`"]);
    assert_eq!(uncovered_v1(&rows, &cases, &["`VT`".into()]), ["`FF`"]);
    Ok(())
}

#[test]
fn uncovered_list_is_current() -> anyhow::Result<()> {
    let rows = parse(INVENTORY)?;
    let actual = uncovered_v1(&rows, &corpus()?, &not_engine()?);
    let text = std::fs::read_to_string(corpus_dir().join("uncovered.txt"))?;
    let listed: Vec<String> = text.lines().map(str::to_owned).collect();
    let newly_covered: Vec<&String> = listed.iter().filter(|k| !actual.contains(k)).collect();
    let newly_uncovered: Vec<&String> = actual.iter().filter(|k| !listed.contains(k)).collect();
    assert!(
        actual == listed,
        "uncovered.txt is out of date; run `cargo run -p vt-diff -- uncovered > \
         tools/vt-diff/corpus/uncovered.txt`\n  newly covered (remove): {newly_covered:?}\n  \
         newly uncovered (check the inventory and covers): {newly_uncovered:?}"
    );
    Ok(())
}

#[test]
fn not_engine_rows_name_v1_inventory_keys() -> anyhow::Result<()> {
    let rows = parse(INVENTORY)?;
    let v1: BTreeSet<_> = rows
        .iter()
        .filter(|r| r.tier == Tier::V1)
        .flat_map(Row::coverage_keys)
        .collect();
    let bad: Vec<String> = not_engine()?
        .into_iter()
        .filter(|k| !v1.contains(k.as_str()))
        .collect();
    assert!(
        bad.is_empty(),
        "not-engine.toml keys that are not v1 keys: {bad:?}"
    );
    Ok(())
}
