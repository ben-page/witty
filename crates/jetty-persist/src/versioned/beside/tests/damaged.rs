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

#[test]
fn a_file_that_cannot_be_read_is_never_written_over_or_removed() {
    let deny = |path: PathBuf, mode: u32| {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    };
    let dir = Folder::new();
    let (main, beside) = (three("main", 1), two("beside", 2));
    dir.write("names.json", &main);
    dir.write("names.v2.json", &beside);

    // The main file: every load and save fails, as for a store of one file.
    deny(dir.path("names.json"), 0o000);
    for result in [
        dir.store::<Three>().load().map(drop),
        dir.store::<Three>().save(&coloured(&[])),
    ] {
        assert!(
            matches!(result, Err(StoreError::Io { action: "read", .. })),
            "{result:?}"
        );
    }
    deny(dir.path("names.json"), 0o600);

    // The file beside it: an older build, whose own file it is, cannot tell whether it is newer.
    deny(dir.path("names.v2.json"), 0o000);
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
    deny(dir.path("names.v2.json"), 0o600);
    assert_eq!(dir.text("names.v2.json"), beside);
    assert_eq!(dir.names(), ["names.json", "names.v2.json"]);
}
