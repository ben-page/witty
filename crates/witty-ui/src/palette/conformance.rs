//! Each palette source contributes the same rows alone or after other sources.

use super::*;
use crate::command::SwitcherEntry;
use crate::profiles::ProfileSource;
use crate::workspaces::WorkspaceSource;
use witty_config::{WindowMode, default_bindings, default_profiles};
use witty_protocol::{TabView, TerminalId, WorkspaceId};

/// Compare every field, including the search words and the whole-name tooltip.
fn assert_rows(actual: &[PaletteEntry], expected: &[PaletteEntry]) {
    assert_eq!(actual.len(), expected.len());
    for (row, want) in actual.iter().zip(expected) {
        assert_eq!(row.label, want.label);
        assert_eq!(row.keywords, want.keywords);
        assert_eq!(row.shortcut, want.shortcut);
        assert_eq!(row.target, want.target);
        assert_eq!(row.uncut, want.uncut);
    }
}

fn conformance<S: PaletteSource>(source: &S, full: &[PaletteTarget], single: &[PaletteTarget]) {
    let bindings = default_bindings();
    let profiles = default_profiles();
    let tabs = [TabView::default(), TabView::default()];
    let workspaces = [SwitcherEntry {
        id: WorkspaceId::from(9),
        name: "Other".into(),
        here: false,
        elsewhere: false,
        needs_you: 0,
    }];
    let populated = WindowFacts {
        workspace: Some(WorkspaceId::from(1)),
        workspaces: &workspaces,
        focused: Some(TerminalId::from(2)),
        profiles: &profiles,
        ..frame_tests::two_tabs(&bindings, &tabs, false)
    };
    let sparse = WindowFacts {
        window_mode: WindowMode::Single,
        has_workspace: true,
        ..WindowFacts::empty()
    };

    // A preceding source's row. Sources may even have targets in common.
    let mut expected = vec![PaletteEntry {
        label: "Previous".into(),
        keywords: "earlier".into(),
        shortcut: Some("Ctrl+1".into()),
        target: PaletteTarget::Command(Command::NewTab),
        uncut: Some(Uncut::Profile(0)),
    }];
    let mut out = expected.clone();
    let rows = |facts: &WindowFacts<'_>, targets: &[PaletteTarget]| {
        let mut alone = Vec::new();
        source.entries(facts, &mut alone);
        let actions: Vec<_> = alone.iter().map(|e| e.target.clone()).collect();
        assert_eq!(actions, targets);
        assert!(alone.iter().all(|e| !e.label.trim().is_empty()));
        alone
    };
    let offered = rows(&populated, full);
    let limited = rows(&sparse, single);
    for (facts, entries) in [
        (&populated, &offered),
        (&sparse, &limited),
        (&populated, &offered),
    ] {
        expected.extend_from_slice(entries);
        source.entries(facts, &mut out);
        assert_rows(&out, &expected);
    }
}

#[test]
fn builtins() {
    let all: Vec<_> = CommandId::ALL
        .iter()
        .copied()
        .map(PaletteTarget::Builtin)
        .collect();
    let single: Vec<_> = CommandId::ALL
        .iter()
        .copied()
        .filter(|id| !matches!(id, CommandId::NewWindow | CommandId::MoveTabToNewWindow))
        .map(PaletteTarget::Builtin)
        .collect();
    conformance(&BuiltinSource, &all, &single);
}

#[test]
fn profiles() {
    conformance(
        &ProfileSource,
        &[
            PaletteTarget::Command(Command::NewTabWith(0)),
            PaletteTarget::Command(Command::NewTabWith(1)),
            PaletteTarget::Deferred(PaletteRow::SplitWithProfile(0)),
            PaletteTarget::Deferred(PaletteRow::SplitWithProfile(1)),
        ],
        &[],
    );
}

#[test]
fn workspaces() {
    let other = WorkspaceId::from(9);
    let to = WorkspaceChoice::Existing(other);
    conformance(
        &WorkspaceSource,
        &[
            PaletteTarget::Command(Command::OpenWorkspace(other)),
            PaletteTarget::Deferred(PaletteRow::MoveTab(to)),
            PaletteTarget::Deferred(PaletteRow::MovePane(to)),
        ],
        &[],
    );
}

#[test]
fn frame_test_profiles() {
    let fish = [PaletteTarget::Command(Command::NewTab)];
    conformance(&frame_tests::Profiles, &fish, &fish);
}
