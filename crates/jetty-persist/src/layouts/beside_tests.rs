//! `layouts.json` beside a newer build's: the store's rules are tested in `versioned::beside`, these are the layouts'.

use super::*;
use crate::test_logs;
use std::fs;
use tempfile::TempDir;

/// What a build of version 5 left, with a field this one does not know.
const NEWER: &str = r#"{"version": 5, "generation": 3, "workspaces": [], "windows": []}"#;

/// A folder whose `layouts.json` is [`NEWER`].
fn folder() -> TempDir {
    test_logs::init();
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("layouts.json"), NEWER).unwrap();
    dir
}

#[test]
fn layouts_are_saved_beside_a_newer_file_and_load_back() {
    let dir = folder();
    let store = JsonLayoutStore::new(dir.path());
    assert_eq!(store.load().unwrap(), SavedLayout::default());
    let layout = super::tests::sample();
    store.save(&layout).unwrap();

    let text = |name: &str| fs::read_to_string(dir.path().join(name)).unwrap();
    assert_eq!(text("layouts.json"), NEWER);
    let saved: Value = serde_json::from_str(&text("layouts.v4.json")).unwrap();
    assert_eq!(saved["version"], 4);
    assert_eq!(saved["generation"], 4);
    assert_eq!(JsonLayoutStore::new(dir.path()).load().unwrap(), layout);
}

#[test]
fn the_layout_store_meets_the_contract_beside_a_newer_file() {
    use jetty_core::conformance::{Retention, layout_store_conformance};
    let mut dirs = Vec::new();
    layout_store_conformance(
        || {
            let dir = folder();
            let store = JsonLayoutStore::new(dir.path());
            dirs.push(dir);
            store
        },
        Retention::Keeps,
    );
    for dir in dirs {
        let newer = fs::read_to_string(dir.path().join("layouts.json")).unwrap();
        assert_eq!(newer, NEWER);
    }
}

/// An upgrade sends these bytes to a server that has no file to compare them with.
#[test]
fn a_layout_sent_without_a_file_has_no_generation() {
    let bytes = encode_layout(&SavedLayout::default());
    let sent: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(sent, serde_json::json!({"version": 4, "workspaces": []}));
}
