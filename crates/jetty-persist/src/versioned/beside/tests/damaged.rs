//! Files that are damaged, or that cannot be read.

use super::*;
use std::fs::Permissions;

#[test]
fn a_damaged_file_costs_only_itself() {
    let torn = r#"{"version": 3, "gener"#;
    // A version and generation that read, and the higher generation: it would win but for its body.
    let bad_body = |version: u32| format!(r#"{{"version":{version},"generation":9,"items":7}}"#);
    let (good_main, good_beside) = (three("main", 5), two("beside", 5));
    let (bad_main, bad_beside) = (bad_body(3), bad_body(2));
    for (main, beside, damaged, expected) in [
        (torn, &*good_beside, "names.json", ("beside", "none")),
        (&*bad_main, &*good_beside, "names.json", ("beside", "none")),
        (&*good_main, torn, "names.v2.json", ("main", "red")),
        (&*good_main, &*bad_beside, "names.v2.json", ("main", "red")),
    ] {
        let dir = Folder::new();
        dir.write("names.json", main);
        dir.write("names.v2.json", beside);

        let (loaded, log) = test_logs::capture(|| dir.load::<Three>());
        assert_eq!(loaded, Some(coloured(&[expected])), "{main} {beside}");
        assert_eq!(warnings(&log), 1, "{log}");
        assert!(
            log.contains(&format!("{damaged}.corrupt-")),
            "names where the file went: {log}"
        );
        let names = dir.names();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(!names.iter().any(|n| n == damaged), "{names:?}");

        dir.save::<Three>(&coloured(&[("next", "blue")]));
        assert_eq!(dir.load::<Three>(), Some(coloured(&[("next", "blue")])));
        let names = dir.names();
        assert_eq!(names.len(), 2, "nothing set aside or left: {names:?}");
    }
}

#[test]
fn a_damaged_file_with_nothing_readable_is_reported() {
    let dir = Folder::new();
    dir.write("names.json", "{ torn");
    dir.write("names.v2.json", "{ torn");
    let loaded = dir.store::<Three>().load();
    assert!(matches!(loaded, Err(StoreError::Corrupt(_))), "{loaded:?}");
    assert_eq!(dir.load::<Three>(), None, "both were moved aside");

    let dir = Folder::new();
    dir.write("names.v2.json", "{ torn");
    let (loaded, log) = test_logs::capture(|| dir.load::<Three>());
    assert_eq!(loaded, None, "there is no main file to report");
    assert_eq!(warnings(&log), 1, "{log}");
}

#[test]
fn a_torn_file_is_written_over_and_the_set_aside_copy_survives() {
    let aside = three("aside", 3);
    // The main file, and an older build's own file beside a newer main one.
    let dir = Folder::new();
    dir.write("names.json", "{ torn");
    dir.write("names.superseded.json", &aside);
    dir.write("names.v2.json", &two("late", 4));
    dir.save::<Three>(&coloured(&[("next", "blue")]));
    assert_eq!(dir.load::<Three>(), Some(coloured(&[("next", "blue")])));
    assert_eq!(dir.text("names.superseded.json"), aside);
    assert_eq!(dir.names(), ["names.json", "names.superseded.json"]);

    let dir = Folder::new();
    dir.write("names.json", &three("newer", 1));
    dir.write("names.superseded.json", &aside);
    dir.write(
        "names.v1.json",
        r#"{"version":1,"generation":4,"names":["late"]}"#,
    );
    dir.write("names.v2.json", "{ torn");
    dir.save::<Two>(&body(&["next"]));
    assert_eq!(dir.load::<Two>(), Some(body(&["next"])));
    assert_eq!(dir.text("names.superseded.json"), aside);
    assert_eq!(
        dir.names(),
        ["names.json", "names.superseded.json", "names.v2.json"]
    );
}

/// Sets the mode of `name`: 0 makes the file unreadable, which root would not notice.
fn chmod(dir: &Folder, name: &str, mode: u32) {
    let path = dir.path(name);
    fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
    if mode == 0 {
        assert!(fs::read(&path).is_err(), "these tests cannot run as root");
    }
}

/// The contents of every file set aside as unread, sorted.
fn unread(dir: &Folder) -> Vec<String> {
    let names = dir.names();
    let unread = names.iter().filter(|n| n.contains(".json.unread-"));
    let mut contents: Vec<String> = unread.map(|n| dir.text(n)).collect();
    contents.sort();
    contents
}

#[test]
fn a_file_load_could_not_read_is_set_aside_by_the_next_save() {
    for readable_again in [true, false] {
        let dir = Folder::new();
        let late = two("late", 90);
        dir.write("names.json", &three("main", 5));
        dir.write("names.v2.json", &late);
        chmod(&dir, "names.v2.json", 0);
        let store = dir.store::<Three>();
        let (loaded, log) = test_logs::capture(|| store.load().unwrap());
        assert_eq!(loaded, Some(coloured(&[("main", "red")])));
        assert_eq!(warnings(&log), 1, "{log}");

        if readable_again {
            chmod(&dir, "names.v2.json", 0o600);
        }
        let save = |name: &str| {
            let next = coloured(&[(name, "blue")]);
            test_logs::capture(|| store.save(&next).unwrap()).1
        };
        let log = save("next");
        assert_eq!(warnings(&log), 1, "{log}");
        assert!(log.contains("names.v2.json.unread-"), "{log}");
        assert_eq!(save("last"), "", "once");

        let names = dir.names();
        assert_eq!(names.len(), 2, "nothing is superseded: {names:?}");
        if !readable_again {
            let aside = names.iter().find(|n| n.contains(".unread-")).unwrap();
            chmod(&dir, aside, 0o600);
        }
        assert_eq!(unread(&dir), [late], "kept whole");
        // Its generation was the highest, but the saves since are the later content.
        assert_eq!(dir.load::<Three>(), Some(coloured(&[("last", "blue")])));
    }
}

#[test]
fn a_main_file_load_could_not_read_costs_no_file() {
    let dir = Folder::new();
    let (main, beside) = (three("main", 5), two("late", 9));
    dir.write("names.json", &main);
    dir.write("names.v2.json", &beside);
    chmod(&dir, "names.json", 0);
    let store = dir.store::<Three>();
    let loaded = store.load();
    assert!(
        matches!(loaded, Err(StoreError::Io { action: "read", .. })),
        "{loaded:?}"
    );
    chmod(&dir, "names.json", 0o600);

    let ((), log) = test_logs::capture(|| store.save(&coloured(&[("next", "blue")])).unwrap());
    assert_eq!(warnings(&log), 2, "{log}");
    assert_eq!(unread(&dir), [main, beside]);
    assert_eq!(dir.names().len(), 3, "{:?}", dir.names());
    assert_eq!(dir.load::<Three>(), Some(coloured(&[("next", "blue")])));
}

#[test]
fn a_newer_main_file_that_can_be_read_again_is_left_alone() {
    let dir = Folder::new();
    let (main, beside) = (three("main", 5), two("late", 9));
    dir.write("names.json", &main);
    dir.write("names.v2.json", &beside);
    chmod(&dir, "names.json", 0);
    let store = dir.store::<Two>();
    assert!(store.load().is_err());
    chmod(&dir, "names.json", 0o600);

    store.save(&body(&["next"])).unwrap();
    assert_eq!(dir.text("names.json"), main);
    assert_eq!(unread(&dir), [beside]);
    assert_eq!(dir.load::<Two>(), Some(body(&["next"])));
}

#[test]
fn an_older_build_never_writes_over_its_own_file_it_could_not_read() {
    let dir = Folder::new();
    let (main, own) = (three("main", 5), two("own", 6));
    dir.write("names.json", &main);
    dir.write("names.v2.json", &own);
    chmod(&dir, "names.v2.json", 0);
    let store = dir.store::<Two>();
    assert_eq!(store.load().unwrap(), None);
    chmod(&dir, "names.v2.json", 0o600);

    store.save(&body(&["next"])).unwrap();
    assert_eq!(unread(&dir), [own]);
    assert_eq!(dir.text("names.json"), main);
    assert_eq!(dir.load::<Two>(), Some(body(&["next"])));
}

#[test]
fn a_folder_that_cannot_be_listed_hides_no_file_from_load() {
    let dir = Folder::new();
    dir.write("names.json", &three("main", 5));
    dir.write("names.v2.json", &two("late", 9));
    chmod(&dir, "", 0o300);
    assert!(fs::read_dir(dir.path("")).is_err(), "not as root");
    let (loaded, log) = test_logs::capture(|| dir.load::<Three>());
    chmod(&dir, "", 0o700);
    assert_eq!(loaded, Some(coloured(&[("late", "none")])));
    assert_eq!(log, "");
}

#[test]
fn a_file_that_can_be_read_again_before_any_save_is_loaded() {
    for unreadable in ["names.json", "names.v2.json"] {
        let dir = Folder::new();
        dir.write("names.json", &three("main", 5));
        dir.write("names.v2.json", &two("late", 9));
        let before = dir.names();
        chmod(&dir, unreadable, 0);
        let store = dir.store::<Three>();
        let _ = store.load();
        assert_eq!(
            dir.names(),
            before,
            "load renames nothing it could not read"
        );
        chmod(&dir, unreadable, 0o600);

        // By a server started again, and by the same one: the second load starts its memory afresh.
        let late = Some(coloured(&[("late", "none")]));
        assert_eq!(dir.load::<Three>(), late);
        assert_eq!(store.load().unwrap(), late);
        store.save(&coloured(&[("next", "blue")])).unwrap();
        assert_eq!(unread(&dir), Vec::<String>::new(), "{unreadable}");
    }
}

#[test]
fn a_file_that_cannot_be_set_aside_is_never_lost() {
    let dir = Folder::new();
    let (main, own) = (three("main", 5), two("own", 6));
    dir.write("names.json", &main);
    dir.write("names.v2.json", &own);
    chmod(&dir, "names.v2.json", 0);
    let (older, newer) = (dir.store::<Two>(), dir.store::<Three>());
    assert_eq!(older.load().unwrap(), None);
    newer.load().unwrap();
    chmod(&dir, "names.v2.json", 0o600);

    // Nothing in the folder can be renamed. It is the file the older build would write.
    chmod(&dir, "", 0o500);
    let failed = older.save(&body(&["next"]));
    assert!(
        matches!(&failed, Err(StoreError::Io { action: "set aside", path, .. }) if path.ends_with("names.v2.json")),
        "{failed:?}"
    );
    assert_eq!(dir.text("names.json"), main);

    // It is not the file the newer build writes, which makes the folder its own again as it writes.
    let save = || newer.save(&coloured(&[("next", "blue")])).unwrap();
    let ((), log) = test_logs::capture(save);
    assert_eq!(warnings(&log), 0, "{log}");
    assert_eq!(dir.names(), ["names.json", "names.v2.json"]);
    assert_eq!(dir.text("names.v2.json"), own);

    // Still remembered: the next save sets it aside.
    save();
    assert_eq!(unread(&dir), [own]);
}

#[test]
fn a_name_taken_by_an_earlier_unread_file_is_not_used_again() {
    let dir = Folder::new();
    let file = dir.path("names.json");
    assert_eq!(unread_name(&file, 7), dir.path("names.json.unread-7"));
    dir.write("names.json.unread-7", "first");
    dir.write("names.json.unread-8", "second");
    assert_eq!(unread_name(&file, 7), dir.path("names.json.unread-9"));
}

/// Files that load could read and the save cannot.
#[test]
fn a_file_that_cannot_be_read_is_never_written_over_or_removed() {
    let dir = Folder::new();
    let (main, beside) = (three("main", 1), two("beside", 2));
    dir.write("names.json", &main);
    dir.write("names.v2.json", &beside);

    // The main file: every load and save fails, as for a store of one file.
    chmod(&dir, "names.json", 0);
    for result in [
        dir.store::<Three>().load().map(drop),
        dir.store::<Three>().save(&coloured(&[])),
    ] {
        assert!(
            matches!(result, Err(StoreError::Io { action: "read", .. })),
            "{result:?}"
        );
    }
    chmod(&dir, "names.json", 0o600);

    // The file beside it: an older build, whose own file it is, cannot tell whether it is newer.
    chmod(&dir, "names.v2.json", 0);
    let refused = dir.store::<Two>().save(&body(&[]));
    assert!(
        matches!(refused, Err(StoreError::Io { action: "read", .. })),
        "{refused:?}"
    );
    // The newer build reads its own file and leaves the other.
    let (loaded, log) = test_logs::capture(|| dir.load::<Three>());
    assert_eq!(loaded, Some(coloured(&[("main", "red")])));
    assert_eq!(warnings(&log), 1, "{log}");
    let ((), log) = test_logs::capture(|| dir.save::<Three>(&coloured(&[("next", "blue")])));
    assert_eq!(warnings(&log), 0, "{log}");
    chmod(&dir, "names.v2.json", 0o600);
    assert_eq!(dir.text("names.v2.json"), beside);
    assert_eq!(dir.names(), ["names.json", "names.v2.json"]);
}
