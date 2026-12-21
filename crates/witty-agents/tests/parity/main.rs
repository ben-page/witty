//! Public adapter contracts. Each capability runs against every registered sample.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "test assertions")]

mod case;
mod cases;
mod rows;
mod scrub;
mod sim;

// Share the scripted process table and host barrier with the host integration tests.
#[allow(
    dead_code,
    clippy::match_wild_err_arm,
    reason = "only the background check needs host support"
)]
#[path = "../host/support.rs"]
mod support;

use case::{Expect, Mark, ParityCase, Row, RowFn};
use std::sync::Arc;
use witty_agents::GenericAdapter;

fn stand_in() -> ParityCase {
    ParityCase {
        name: "stand-in",
        adapter: Arc::new(GenericAdapter::new()),
        expect: Expect {
            id: "sample",
            activity_source: case::ActivitySource::HooksOnly,
            ..Expect::default()
        },
        mark: |row| match row {
            Row::DetectByStatus => Mark::Supported,
            _ => Mark::KnownGap(0),
        },
    }
}

#[test]
fn supported_row_failing_is_reported() {
    let err = evaluate(
        &stand_in(),
        Row::DetectByStatus,
        |_| Err("no status".into()),
    )
    .unwrap_err();
    assert_eq!(
        err,
        "stand-in: DetectByStatus: supported but failed: no status"
    );
}

#[test]
fn known_gap_row_passing_is_reported() {
    let err = evaluate(&stand_in(), Row::Resume, |_| Ok(())).unwrap_err();
    assert_eq!(err, "stand-in: Resume: now passes: remove KnownGap(#0)");
}

#[test]
fn panicking_row_is_named() {
    let err = evaluate(&stand_in(), Row::Resume, |_| panic!("broken monitor")).unwrap_err();
    assert!(
        err.starts_with("panicked: stand-in: Resume: broken monitor"),
        "{err}"
    );
}

fn cases() -> Vec<ParityCase> {
    vec![
        cases::claude::claude(),
        cases::codex::codex(),
        cases::agy::agy(),
    ]
}

fn evaluate(case: &ParityCase, row: Row, f: RowFn) -> Result<(), String> {
    let label = format!("{}: {row:?}", case.name);
    let result =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(case))).map_err(|panic| {
            let message = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("non-string panic");
            format!("panicked: {label}: {message}")
        })?;
    match ((case.mark)(row), result) {
        (Mark::Supported, Ok(())) => Ok(()),
        (Mark::Supported, Err(err)) => Err(format!("{label}: supported but failed: {err}")),
        (Mark::KnownGap(n), Ok(())) => Err(format!("{label}: now passes: remove KnownGap(#{n})")),
        (Mark::KnownGap(n), Err(err)) => {
            eprintln!("{label}: #{n}: {err}");
            Ok(())
        }
    }
}

fn check(row: Row, f: RowFn) {
    let errors: Vec<_> = cases()
        .iter()
        .filter_map(|c| {
            if matches!((c.mark)(row), Mark::KnownGap(0)) {
                return Some(format!("{}: {row:?}: missing gap issue", c.name));
            }
            evaluate(c, row, f).err()
        })
        .collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

macro_rules! checks {
    ($($row:ident => $check:ident),+ $(,)?) => {
        $(#[test]
        fn $check() {
            check(Row::$row, rows::$check);
        })+
    };
}

checks! {
    DetectByProfile => detect_by_profile,
    DetectByProcess => detect_by_process,
    DetectHoweverLaunched => detect_however_launched,
    DetectByHook => detect_by_hook,
    DetectByStatus => detect_by_status,
    SessionAndTitle => session_and_title,
    ActivityFromFiles => activity_from_files,
    ActivityFromHooks => activity_from_hooks,
    LaunchHooks => launch_hooks,
    GlobalHooks => global_hooks,
    Resume => resume,
    FileRoots => file_roots,
    BehindShell => behind_shell,
    BuiltinProfile => builtin_profile,
    UserDocs => user_docs,
}

#[test]
fn dedicated_adapters_supply_distinct_tab_icons() {
    use witty_core::AgentAdapter;

    let mut seen = std::collections::HashSet::new();
    for case in cases() {
        let icon = case.adapter.icon().expect(case.name);
        assert!(
            icon.iter().any(|[x, y, u, v]| x != u || y != v),
            "empty icon for {}",
            case.name
        );
        assert!(seen.insert(icon), "duplicate icon for {}", case.name);
    }
    assert_eq!(GenericAdapter::new().icon(), None);
}

#[test]
fn every_known_agent_has_a_case() {
    // The server's known_agents_are_registered_adapters checks this same list
    // against registered_adapters in both directions, excluding generic.
    let cases = cases();
    for &(id, name) in witty_config::KNOWN_AGENTS {
        let matching: Vec<_> = cases.iter().filter(|c| c.expect.id == id).collect();
        assert_eq!(matching.len(), 1, "expected one parity case for {id}");
        let case = matching[0];
        assert_eq!(case.adapter.id().as_str(), id, "wrong adapter for {id}");
        assert_eq!(
            case.expect.display_name, name,
            "wrong display name for {id}"
        );
    }
}

#[test]
fn every_case_has_complete_samples() {
    for c in cases() {
        let e = c.expect;
        assert!(
            !e.activity.is_empty() && !e.secrets.is_empty(),
            "missing expectations for {}",
            c.name
        );
        assert!(
            e.settings_path.is_some() && !e.settings.is_empty(),
            "missing settings for {}",
            c.name
        );
        let settings: serde_json::Value = serde_json::from_slice(e.settings).unwrap();
        assert!(
            settings.as_object().is_some_and(|map| !map.is_empty()),
            "empty settings for {}",
            c.name
        );
        for payload in &e.hooks {
            let hook: serde_json::Value = serde_json::from_slice(payload).unwrap();
            assert!(hook.is_object(), "invalid hook for {}", c.name);
        }
        assert!(
            !e.hooks.is_empty()
                && e.hooks
                    .iter()
                    .any(|p| String::from_utf8_lossy(p).contains(e.session)),
            "hooks lack session for {}",
            c.name
        );
        if matches!(e.activity_source, case::ActivitySource::Files) {
            let path = e.transcript.expect("missing transcript path");
            let (_, transcript) = e
                .files
                .iter()
                .find(|(p, _)| *p == path)
                .expect("missing transcript sample");
            let data = std::str::from_utf8(transcript).unwrap();
            for (cmd, _) in &e.activity {
                assert!(data.contains(cmd), "{} transcript missing {cmd}", c.name);
            }
        }
        for (cmd, _) in e.activity {
            assert!(
                e.hooks
                    .iter()
                    .any(|p| String::from_utf8_lossy(p).contains(&cmd)),
                "{} hooks missing {cmd}",
                c.name
            );
        }
    }
}

#[test]
fn missing_launch_decoder_is_not_a_gap() {
    let mut sample = cases::claude::claude();
    sample.expect.launch_settings = None;
    sample.mark = |_| Mark::KnownGap(1);
    let err = evaluate(&sample, Row::LaunchHooks, rows::launch_hooks).unwrap_err();
    assert!(
        err.starts_with("panicked:") && err.contains("decoder"),
        "{err}"
    );
}

#[test]
fn launcher_samples_identify_different_programs() {
    let samples = cases();
    for (i, c) in samples.iter().enumerate() {
        for p in &c.expect.launched {
            for other in &samples[..i] {
                assert!(
                    !other.expect.launched.contains(p),
                    "indistinguishable launchers for {} and {}",
                    c.name,
                    other.name
                );
            }
        }
    }
}

#[test]
fn hooks_only_title_comes_from_root_status() {
    let c = cases::agy::agy();
    assert_eq!(rows::observed_title(&c, &[]).as_deref(), c.expect.title);
}
