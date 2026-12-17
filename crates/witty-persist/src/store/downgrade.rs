use super::*;
use crate::versioned::Future;
use std::fs;
use witty_core::RECENTLY_CLOSED_CAP;

fn sessions(items: &[(&str, u64)]) -> Vec<SessionRecord> {
    items
        .iter()
        .map(|&(title, id)| SessionRecord {
            id: SessionId::from(id),
            cwd: None,
            title: title.into(),
            closed_at_unix: UnixSeconds(id),
            last_command: Some(format!("make {title}")),
            agent: None,
            profile: None,
        })
        .collect()
}

fn body(items: &[SessionRecord]) -> BodyDto {
    BodyDto {
        items: items.iter().map(RecordDto::from).collect(),
    }
}

fn records(body: BodyDto) -> Vec<SessionRecord> {
    body.items.into_iter().map(SessionRecord::from).collect()
}

#[test]
fn downgrade_keeps_both_histories_with_distinct_ids_even_if_cleanup_is_interrupted() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(FILE_NAME);
    let side = dir.path().join("recently-closed.v1.json");
    let newer = || VersionedJsonFile::<Future<SessionFormat, 2>>::new(main.clone());
    let older = || JsonSessionStore::new(dir.path());
    let prior = sessions(&[("before", 5), ("earlier", 3)]);
    newer().save(&body(&prior)).unwrap();
    let original = fs::read(&main).unwrap();
    assert_eq!(older().load().unwrap(), Vec::new());
    let during = sessions(&[("during", 3), ("also", 1)]);
    older().save(&during).unwrap();
    assert_eq!(older().load().unwrap(), during);
    assert_eq!(fs::read(&main).unwrap(), original);
    let leftover = fs::read(&side).unwrap();
    let mut merged = during;
    merged[0].id = SessionId::from(7);
    merged[1].id = SessionId::from(6);
    merged.extend(prior);
    for _ in 0..2 {
        assert_eq!(records(newer().load().unwrap().unwrap()), merged);
    }
    newer().save(&body(&merged)).unwrap();
    assert_eq!(
        fs::read(main.with_extension("superseded.json")).unwrap(),
        original
    );
    assert!(!side.exists());
    fs::write(&side, leftover).unwrap();
    assert_eq!(records(newer().load().unwrap().unwrap()), merged);
    assert!(older().load().unwrap().is_empty(), "already consumed");
    older().save(&sessions(&[("again", 1)])).unwrap();
    let mut expected = sessions(&[("again", 1)]);
    expected[0].id = SessionId::from(8);
    expected.extend(merged);
    assert_eq!(records(newer().load().unwrap().unwrap()), expected);
}

#[test]
fn downgrade_through_two_versions_merges_only_unconsumed_sessions_up_to_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(FILE_NAME);
    let three = VersionedJsonFile::<Future<SessionFormat, 3>>::new(main.clone());
    let two = VersionedJsonFile::<Future<SessionFormat, 2>>::new(main);
    let one = JsonSessionStore::new(dir.path());
    let prior = sessions(
        &(1..=RECENTLY_CLOSED_CAP as u64)
            .rev()
            .map(|id| ("three", id))
            .collect::<Vec<_>>(),
    );
    three.save(&body(&prior)).unwrap();
    two.save(&body(&sessions(&[("two", 1)]))).unwrap();
    one.save(&sessions(&[("one", 1)])).unwrap();
    let all = records(three.load().unwrap().unwrap());
    assert_eq!(all.len(), RECENTLY_CLOSED_CAP);
    assert_eq!(
        [all[0].title.as_str(), all[1].title.as_str()],
        ["one", "two"]
    );
    assert_eq!(&all[2..], &prior[..RECENTLY_CLOSED_CAP - 2]);
    let side = dir.path().join("recently-closed.v1.json");
    let stale = fs::read(&side).unwrap();
    let partial = two.load().unwrap().unwrap();
    two.save(&partial).unwrap();
    fs::write(&side, stale).unwrap();
    assert!(one.load().unwrap().is_empty(), "v2 has already consumed v1");
    assert_eq!(records(three.load().unwrap().unwrap()), all);
}

#[test]
fn downgrade_failed_backup_leaves_both_sources_readable() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(FILE_NAME);
    let newer = || VersionedJsonFile::<Future<SessionFormat, 2>>::new(main.clone());
    newer().save(&body(&sessions(&[("main", 2)]))).unwrap();
    let original = fs::read(&main).unwrap();
    JsonSessionStore::new(dir.path())
        .save(&sessions(&[("older", 2)]))
        .unwrap();
    let side = main.with_extension("v1.json");
    let saved = fs::read(&side).unwrap();
    let merged = newer().load().unwrap().unwrap();
    fs::create_dir(main.with_extension("superseded.json")).unwrap();
    assert!(newer().save(&merged).is_err());
    assert_eq!(fs::read(&main).unwrap(), original);
    assert_eq!(fs::read(&side).unwrap(), saved);
    assert_eq!(records(newer().load().unwrap().unwrap()).len(), 2);
}

#[test]
fn downgrade_near_the_id_limit_keeps_good_records_and_drops_damaged_ones() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(FILE_NAME);
    let newer = VersionedJsonFile::<Future<SessionFormat, 2>>::new(main);
    newer
        .save(&body(&sessions(&[
            ("prior", witty_core::ID_LIMIT - 1),
            ("duplicate", witty_core::ID_LIMIT - 1),
        ])))
        .unwrap();
    JsonSessionStore::new(dir.path())
        .save(&sessions(&[("bad", u64::MAX), ("during", 1)]))
        .unwrap();
    let merged = records(newer.load().unwrap().unwrap());
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].title, "during");
    assert_eq!(merged[1].title, "prior");
    assert!(merged[0].id > merged[1].id && merged[0].id.get() < witty_core::ID_LIMIT);
}

#[test]
fn downgrade_failure_after_backup_does_not_hide_the_prior_history() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join(FILE_NAME);
    let newer = VersionedJsonFile::<Future<SessionFormat, 2>>::new(main.clone());
    newer.save(&body(&sessions(&[("main", 2)]))).unwrap();
    let original = fs::read(&main).unwrap();
    JsonSessionStore::new(dir.path())
        .save(&sessions(&[("older", 2)]))
        .unwrap();
    crate::versioned::fail_after_backup::<SessionFormat>(&main);
    assert_eq!(
        fs::read(main.with_extension("superseded.json")).unwrap(),
        original
    );
    assert_eq!(fs::read(&main).unwrap(), original);
    assert_eq!(records(newer.load().unwrap().unwrap()).len(), 2);
}
