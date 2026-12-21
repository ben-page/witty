use super::*;
use std::fs;
use witty_core::{ClientState, ClientStateStore, StoreError};

#[test]
fn the_json_client_state_store_meets_the_store_contract() {
    use witty_core::conformance::{Retention, client_state_store_conformance};
    let mut dirs = Vec::new();
    client_state_store_conformance(
        || {
            let dir = tempfile::tempdir().unwrap();
            let store = JsonClientStateStore::new(dir.path());
            dirs.push(dir);
            store
        },
        Retention::Keeps,
    );
}

#[test]
fn client_state_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonClientStateStore::new(dir.path());
    let mut state = ClientState::default().with_scratch_height(0.55);
    for (ws, width) in [(9, 322), (19, 428)] {
        state
            .workspaces
            .entry(ws.into())
            .or_default()
            .git_sidebar_width = Some(width);
    }
    store.save(&state).unwrap();
    assert_eq!(store.load().unwrap(), state);
}

#[test]
fn missing_client_state_loads_default() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonClientStateStore::new(dir.path());
    assert_eq!(store.load().unwrap(), ClientState::default());
}

#[test]
fn corrupt_client_state_is_moved_aside() {
    for content in ["{ not json", r#"{"version": 0, "scratch_height": 0.5}"#] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("client-state.json");
        fs::write(&file, content).unwrap();
        let store = JsonClientStateStore::new(dir.path());
        assert!(matches!(store.load(), Err(StoreError::Corrupt(_))));
        assert!(!file.exists());
        let kept: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|n| n.starts_with("client-state.json.corrupt-"))
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(
            fs::read_to_string(dir.path().join(&kept[0])).unwrap(),
            content
        );
        assert_eq!(store.load().unwrap(), ClientState::default());
    }
}

#[test]
fn loaded_height_is_clamped() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("client-state.json"),
        r#"{"version": 1, "scratch_height": 7.0}"#,
    )
    .unwrap();
    let store = JsonClientStateStore::new(dir.path());
    assert!((store.load().unwrap().scratch_height() - 0.90).abs() < f32::EPSILON);
}

#[test]
fn load_removes_stale_temp_files() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonClientStateStore::new(dir.path());
    let stale = dir.path().join(".client-state.json.1.0.witty-tmp");
    let file = fs::File::create(&stale).unwrap();
    file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600))
        .unwrap();
    drop(file);
    store.load().unwrap();
    assert!(!stale.exists());
}

#[test]
fn the_overview_layout_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonClientStateStore::new(dir.path());
    let mut state = ClientState::default();
    state.overview = witty_core::OverviewLayout {
        group: witty_core::OverviewGrouping::Workspace,
        quiet_folded: false,
        closed_folded: true,
    };
    store.save(&state).unwrap();
    assert_eq!(store.load().unwrap(), state);
}

#[test]
fn a_file_from_before_the_overview_layout_loads_its_default() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("client-state.json"),
        r#"{"version": 1, "scratch_height": 0.5}"#,
    )
    .unwrap();
    let store = JsonClientStateStore::new(dir.path());
    let loaded = store.load().unwrap();
    assert!((loaded.scratch_height() - 0.5).abs() < f32::EPSILON);
    assert_eq!(loaded.overview, witty_core::OverviewLayout::default());
}

#[test]
fn witty_mode_round_trips_and_defaults_on() {
    let dir = tempfile::tempdir().unwrap();
    let store = JsonClientStateStore::new(dir.path());
    let mut state = ClientState::default();
    state.witty_mode = false;
    store.save(&state).unwrap();
    assert!(!store.load().unwrap().witty_mode);
    fs::write(
        dir.path().join("client-state.json"),
        r#"{"version": 1, "scratch_height": 0.5}"#,
    )
    .unwrap();
    assert!(store.load().unwrap().witty_mode);
    assert!(ClientState::default().witty_mode);
}

#[test]
fn downgrade_restores_the_latest_whole_client_state() {
    use crate::versioned::Future;
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(FILE_NAME);
    let newer = || VersionedJsonFile::<Future<ClientStateFormat, 2>>::new(main.clone());
    let older = JsonClientStateStore::new(dir.path());
    let first = r#"{"version":2,"generation":5,"scratch_height":0.5,"witty_mode":false}"#;
    fs::write(&main, first).unwrap();
    assert_eq!(older.load().unwrap(), ClientState::default());
    let state = ClientState::default().with_scratch_height(0.6);
    older.save(&state).unwrap();
    assert_eq!(JsonClientStateStore::new(dir.path()).load().unwrap(), state);
    assert_eq!(fs::read_to_string(&main).unwrap(), first);
    crate::versioned::fail_after_backup::<ClientStateFormat>(&main);
    assert_eq!(fs::read_to_string(&main).unwrap(), first);
    let body = newer().load().unwrap().unwrap();
    newer().save(&body).unwrap();
    let loaded = newer().load().unwrap().unwrap();
    assert!((loaded.scratch_height - 0.6).abs() < f32::EPSILON);
    assert!(loaded.witty_mode);
    assert_eq!(
        fs::read_to_string(main.with_extension("superseded.json")).unwrap(),
        first
    );
}

#[test]
fn downgrade_concurrent_clients_leave_one_complete_state_beside_the_newer_file() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(FILE_NAME);
    let original = r#"{"version":2,"generation":37,"scratch_height":0.5}"#;
    fs::write(&main, original).unwrap();
    let mut a = ClientState::default().with_scratch_height(0.2);
    a.witty_mode = false;
    let b = ClientState::default().with_scratch_height(0.8);
    let together = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for state in [&a, &b] {
            let together = &together;
            let store = JsonClientStateStore::new(dir.path());
            scope.spawn(move || {
                together.wait();
                store.save(state).unwrap();
            });
        }
    });
    assert_eq!(fs::read_to_string(&main).unwrap(), original);
    let loaded = JsonClientStateStore::new(dir.path()).load().unwrap();
    assert!([a, b].contains(&loaded));
    let saved: Value =
        serde_json::from_slice(&fs::read(main.with_extension("v1.json")).unwrap()).unwrap();
    assert_eq!(saved["generation"], 39);
}

#[test]
fn tree_sort_defaults_off_for_old_files_and_round_trips_each_choice() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join(FILE_NAME),
        r#"{"version":1,"scratch_height":0.5}"#,
    )
    .unwrap();
    let store = JsonClientStateStore::new(dir.path());
    let mut state = store.load().unwrap();
    assert_eq!(
        state.tree_sort,
        witty_core::git::explore::TreeSort::default()
    );
    for bits in 0..8 {
        state.tree_sort.ignore_case = bits & 1 != 0;
        state.tree_sort.folders_first = bits & 2 != 0;
        state.tree_sort.reverse = bits & 4 != 0;
        store.save(&state).unwrap();
        assert_eq!(store.load().unwrap(), state);
    }
}
