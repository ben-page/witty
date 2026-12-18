//! The reference engines fail exactly the conformance cases `known-failures.toml` lists. witty-vt's
//! known failures are `vt-diff`'s, which the gate keeps exact.

use std::path::Path;

use vt_diff::conformance::{audit, load_known_failures, run};
use vt_diff::spec::load_dir;
use vt_reference::KNOWN_FAILURES;
use vt_reference::reference::{self, EngineKind};

#[test]
fn failures_match_known_failures() -> anyhow::Result<()> {
    let cases = load_dir(Path::new(vt_diff::CORPUS_DIR))?;
    let known = load_known_failures(&std::fs::read_to_string(KNOWN_FAILURES)?)?;
    let engines = reference::boxed(&EngineKind::REFERENCES);
    let names: Vec<&str> = engines.iter().map(|e| e.name()).collect();
    let results = run(&cases, &engines);
    for (case, result) in cases.iter().zip(&results) {
        if case.expect.cells.iter().any(|cell| cell.link.is_some()) {
            assert!(
                result.unsupported.is_empty(),
                "a link case was skipped: {result:?}"
            );
        }
    }
    let problems = audit(&known, &results, &names);
    assert!(
        problems.is_empty(),
        "{} problem(s):\n  {}",
        problems.len(),
        problems.join("\n  ")
    );
    Ok(())
}

#[test]
fn every_engine_checks_the_link_on_the_requested_cell() -> anyhow::Result<()> {
    use vt_diff::conformance::{Outcome, check};
    use vt_diff::spec::parse_file;

    let doc = r#"
[[case]]
name = "links"
covers = ["Hyperlink storage"]
size = [10, 2]
steps = [{ bytes = '\e[2;2H\e]8;id=7_rio;https://a\e\\a\e]8;;\e\\b' }]
principle = 4
sources = ["test"]
[case.expect]
cells = [
    { row = 1, col = 1, link = { uri = "https://a", id = "7_rio" } },
    { row = 1, col = 2, link = "none" },
]
"#;
    for engine in EngineKind::ALL {
        let run = |text: &str| -> anyhow::Result<Outcome> {
            let cases = parse_file("links.toml", text)?;
            Ok(check(&cases[0], &engine))
        };
        assert_eq!(run(doc)?, Outcome::Pass, "{engine:?}");
        for (wrong, at) in [
            (
                doc.replace("https://a\"", "https://b\""),
                "cell (1, 1) link",
            ),
            (doc.replace("\"7_rio\"", "\"8_rio\""), "cell (1, 1) link"),
            (
                doc.replace(r#"{ uri = "https://a", id = "7_rio" }"#, "\"none\""),
                "cell (1, 1) link",
            ),
            (
                doc.replace("\"none\"", r#"{ uri = "https://a" }"#),
                "cell (1, 2) link",
            ),
        ] {
            let got = run(&wrong)?;
            assert!(
                matches!(&got, Outcome::Fail(m) if m.len()==1 && m[0].starts_with(at)),
                "{engine:?}: {got:?}"
            );
        }
    }
    Ok(())
}
