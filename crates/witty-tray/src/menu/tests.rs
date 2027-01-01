#![allow(
    clippy::assert_is_empty,
    clippy::many_single_char_names,
    clippy::similar_names,
    clippy::items_after_statements
)]
use super::*;
use crate::fixtures::{muted, one, term, tid, view, with, ws};
use witty_protocol::StatusView;

fn action(label: &str) -> MenuEntry {
    MenuEntry::Action {
        id: 0,
        label: label.into(),
        enabled: true,
        visible: true,
    }
}

/// Whether `entry` is shown.
fn shown(entry: &MenuEntry) -> bool {
    match entry {
        MenuEntry::Action { visible, .. } | MenuEntry::Submenu { visible, .. } => *visible,
        MenuEntry::Separator { .. } => true,
    }
}

/// The labels of the entries shown.
fn labels(items: &[MenuEntry]) -> Vec<String> {
    items
        .iter()
        .filter(|i| shown(i))
        .map(|i| match i {
            MenuEntry::Action { label, .. } | MenuEntry::Submenu { label, .. } => label.clone(),
            _ => "---".into(),
        })
        .collect()
}

fn id_of(items: &[MenuEntry], label: &str) -> u32 {
    items
        .iter()
        .find_map(|i| match i {
            MenuEntry::Action {
                id,
                label: l,
                enabled: true,
                visible: true,
            } if l == label => Some(*id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no action {label} in {items:?}"))
}

/// The id of the entry labelled `label`, enabled or not.
fn id_of_any(items: &[MenuEntry], label: &str) -> u32 {
    items
        .iter()
        .find_map(|i| match i {
            MenuEntry::Action { id, label: l, .. } if l == label => Some(*id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no entry {label} in {items:?}"))
}

fn two_workspaces() -> OverviewView {
    view(vec![
        ws(
            1,
            "api",
            Some(3),
            vec![term(1, StatusView::NeedsYou), term(2, StatusView::Working)],
        ),
        ws(2, "docs", None, vec![term(3, StatusView::NeedsYou)]),
    ])
}

mod label_text;
mod layout;
mod stable_ids;

#[test]
fn git_only_workspaces_are_reachable_without_a_fake_terminal() {
    let v = view(vec![ws(5, "review", None, Vec::new())]);
    let (_, actions) = tray_model(&v, &MenuState::default());
    assert!(
        actions
            .id_of(&TrayAction::Workspace(WorkspaceId(5)))
            .is_some()
    );
}
