//! An upgrade's restore warns of a saved workspace over the terminal cap, as a plain start's does (#635).

use jetty_core::{MAX_WORKSPACE_TERMINALS, SavedLayout, SavedTab, SavedWorkspace};

use crate::router::restore::cap_tests::{chain, workspace};
use crate::router::test_support::{RouterHarness, capture_logs, config};

fn named(name: &str, tabs: Vec<SavedTab>, scratch: bool) -> SavedWorkspace {
    let mut sw = workspace(tabs, scratch);
    sw.name = name.into();
    sw
}

fn one_terminal_tabs(n: usize) -> Vec<SavedTab> {
    (0..n).map(|_| chain(0)).collect()
}

/// The log lines of an upgrade's restore of `saved`, none of its terminals taken over, at `WARN`.
fn warnings(saved: Option<SavedLayout>) -> Vec<String> {
    let mut h = RouterHarness::new(config());
    let log = capture_logs(|| {
        let _ = h.r.restore_taken(saved, &[]);
    });
    log.lines()
        .filter(|l| l.contains(" WARN "))
        .map(str::to_owned)
        .collect()
}

fn layout(workspaces: Vec<SavedWorkspace>) -> SavedLayout {
    SavedLayout { workspaces }
}

#[test]
fn an_upgrade_warns_of_a_workspace_over_the_cap() {
    let over = named("big", one_terminal_tabs(MAX_WORKSPACE_TERMINALS + 1), false);
    let small = named("small", one_terminal_tabs(1), false);

    let warned = warnings(Some(layout(vec![over, small])));

    assert_eq!(warned.len(), 1, "{warned:?}");
    assert!(warned[0].contains("big"), "{}", warned[0]);
    assert!(
        warned[0].contains(&(MAX_WORKSPACE_TERMINALS + 1).to_string()),
        "{}",
        warned[0]
    );
    assert!(!warned[0].contains("small"), "{}", warned[0]);
}

#[test]
fn a_workspace_at_the_cap_draws_no_warning() {
    let at = named("full", one_terminal_tabs(MAX_WORKSPACE_TERMINALS), false);

    assert_eq!(warnings(Some(layout(vec![at]))), Vec::<String>::new());
}

#[test]
fn a_scratch_terminal_counts_toward_the_cap() {
    let at = named("full", one_terminal_tabs(MAX_WORKSPACE_TERMINALS), true);

    assert_eq!(warnings(Some(layout(vec![at]))).len(), 1);
}

#[test]
fn no_saved_layout_draws_no_warning() {
    assert_eq!(warnings(None), Vec::<String>::new());
}
