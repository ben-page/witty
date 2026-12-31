use super::*;
use std::fs;
use witty_core::AdapterId;
use witty_core::{ConsentState, ConsentStore, StoreError};

#[test]
fn the_json_consent_store_meets_the_store_contract() {
    use witty_core::conformance::{Retention, consent_store_conformance};
    let mut dirs = Vec::new();
    consent_store_conformance(
        || {
            let dir = tempfile::tempdir().unwrap();
            let store = JsonConsentStore::new(dir.path());
            dirs.push(dir);
            store
        },
        Retention::Keeps,
    );
}

#[test]
fn consent_store_round_trips_and_quarantines_corrupt() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonConsentStore::new(dir.path());
    assert_eq!(store.load().unwrap(), Vec::new(), "missing loads empty");

    let items = vec![
        (
            AdapterId::new("claude-code").expect("adapter id"),
            ConsentState::Never,
        ),
        (AdapterId::new("codex").unwrap(), ConsentState::Added),
    ];
    store.save(&items).unwrap();
    assert_eq!(store.load().unwrap(), items);
    let file = dir.path().join("agent-consent.json");
    let v: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"version": 1, "generation": 1, "items": [
            {"adapter": "claude-code", "state": "never"},
            {"adapter": "codex", "state": "added"},
        ]})
    );

    // An adapter id core rejects drops that answer; the file is kept.
    let bad_id = r#"{"version": 1, "items": [{"adapter": "Bad Id", "state": "never"}]}"#;
    fs::write(&file, bad_id).unwrap();
    assert_eq!(store.load().unwrap(), Vec::new(), "Bad Id");
    assert_eq!(fs::read_to_string(&file).unwrap(), bad_id, "Bad Id");
    fs::remove_file(&file).unwrap();

    for content in [
        "{ not json",
        r#"{"version": 0, "items": []}"#,
        r#"{"version": 1, "items": [{"adapter": "claude-code", "state": "maybe"}]}"#,
    ] {
        fs::write(&file, content).unwrap();
        assert!(
            matches!(store.load(), Err(StoreError::Corrupt(_))),
            "{content}"
        );
        assert!(!file.exists(), "{content}");
        let kept: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("agent-consent.json.corrupt-")
            })
            .collect();
        assert_eq!(kept.len(), 1, "{content}");
        assert_eq!(fs::read_to_string(&kept[0]).unwrap(), content);
        fs::remove_file(&kept[0]).unwrap();
        assert_eq!(store.load().unwrap(), Vec::new());
    }
}

#[test]
fn one_bad_adapter_id_drops_that_answer_only() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("agent-consent.json");
    let content = r#"{"version": 1, "items": [
        {"adapter": "claude-code", "state": "never"},
        {"adapter": "Bad Id", "state": "added"},
        {"adapter": "codex", "state": "added"}
    ]}"#;
    fs::write(&file, content).unwrap();
    let store = JsonConsentStore::new(dir.path());
    assert_eq!(
        store.load().unwrap(),
        vec![
            (
                AdapterId::new("claude-code").expect("adapter id"),
                ConsentState::Never
            ),
            (AdapterId::new("codex").unwrap(), ConsentState::Added),
        ]
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        content,
        "load changes nothing"
    );
    assert_eq!(
        fs::read_dir(dir.path()).unwrap().count(),
        1,
        "no .corrupt- file"
    );
}

#[test]
fn consent_load_removes_stale_temp_files() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonConsentStore::new(dir.path());
    let stale = dir.path().join(".agent-consent.json.1.0.witty-tmp");
    let file = fs::File::create(&stale).unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .unwrap();
    drop(file);
    store.load().unwrap();
    assert!(!stale.exists());
}

#[test]
fn downgrade_keeps_each_adapters_latest_answer() {
    use crate::versioned::Future;

    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(FILE_NAME);
    let newer = || VersionedJsonFile::<Future<ConsentFormat, 2>>::new(main.clone());
    let older = JsonConsentStore::new(dir.path());
    let first = r#"{"version":2,"generation":5,"items":[
        {"adapter":"keep","state":"never"},{"adapter":"change","state":"added"}]}"#;
    fs::write(&main, first).unwrap();
    assert_eq!(older.load().unwrap(), Vec::new());
    let answers = vec![
        (AdapterId::new("change").unwrap(), ConsentState::Never),
        (AdapterId::new("new").unwrap(), ConsentState::Added),
    ];
    older.save(&answers).unwrap();
    assert_eq!(JsonConsentStore::new(dir.path()).load().unwrap(), answers);
    assert_eq!(fs::read_to_string(&main).unwrap(), first);
    let merged = newer().load().unwrap().unwrap();
    newer().save(&merged).unwrap();
    let loaded = newer().load().unwrap().unwrap();
    let mut got = loaded
        .items
        .into_iter()
        .map(|i| i.into_core().unwrap())
        .collect::<Vec<_>>();
    got.sort_by_key(|(id, _)| id.as_str().to_owned());
    assert_eq!(
        got,
        [
            answers[0].clone(),
            (AdapterId::new("keep").unwrap(), ConsentState::Never),
            answers[1].clone()
        ]
    );
}

/// The answers about messages between agents are kept apart from those about the global integrations. No answer is read
/// out of a file that is missing, damaged or newer.
#[test]
fn the_answers_about_messages_have_a_file_of_their_own() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonConsentStore::messaging(dir.path());
    assert_eq!(store.load().unwrap(), Vec::new(), "missing");
    let id = |id| AdapterId::new(id).unwrap();
    let answers = vec![
        (id("claude-code"), ConsentState::Added),
        (id("codex"), ConsentState::Never),
    ];
    store.save(&answers).unwrap();
    assert_eq!(store.load().unwrap(), answers);
    let hooks = JsonConsentStore::new(dir.path());
    assert_eq!(hooks.load().unwrap(), Vec::new(), "the other answers");

    let file = dir.path().join("agent-messaging-consent.json");
    fs::write(&file, "{ not json").unwrap();
    assert!(matches!(store.load(), Err(StoreError::Corrupt(_))));
    let newer = r#"{"version": 2, "items": [{"adapter": "codex", "state": "added"}]}"#;
    fs::write(&file, newer).unwrap();
    assert_eq!(store.load().unwrap(), Vec::new(), "newer");
}
