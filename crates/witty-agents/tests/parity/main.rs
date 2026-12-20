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
        .filter_map(|c| evaluate(c, row, f).err())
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
