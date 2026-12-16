use super::*;
use crate::test_logs;
use crate::versioned::tests::{Body, Names, body, listing};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{File, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;
use tempfile::TempDir;

/// The older build: the two-version format, saving beside a newer file.
struct Two;

impl JsonFormat for Two {
    const VERSION: u32 = 2;
    const SAVES_BESIDE: bool = true;
    type Body = Body;

    fn migrate(from: u32, body: Value) -> Result<Value, serde_json::Error> {
        Names::migrate(from, body)
    }
}

/// The newer build: its items also have a colour, "none" for one an older build saved.
struct Three;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Coloured {
    items: Vec<ColouredItem>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct ColouredItem {
    name: String,
    colour: String,
}

impl JsonFormat for Three {
    const VERSION: u32 = 3;
    const SAVES_BESIDE: bool = true;
    type Body = Coloured;

    fn migrate(from: u32, body: Value) -> Result<Value, serde_json::Error> {
        if from < 2 {
            return Names::migrate(from, body);
        }
        let two = Body::deserialize(body)?;
        serde_json::to_value(Coloured {
            items: two
                .items
                .into_iter()
                .map(|i| ColouredItem {
                    name: i.name,
                    colour: "none".into(),
                })
                .collect(),
        })
    }
}

/// A newer build still, whose version 4 reads as version 3.
struct Four;

impl JsonFormat for Four {
    const VERSION: u32 = 4;
    const SAVES_BESIDE: bool = true;
    type Body = Coloured;

    fn migrate(from: u32, body: Value) -> Result<Value, serde_json::Error> {
        match from {
            3 => Ok(body),
            _ => Three::migrate(from, body),
        }
    }
}

fn coloured(items: &[(&str, &str)]) -> Coloured {
    Coloured {
        items: items
            .iter()
            .map(|(name, colour)| ColouredItem {
                name: (*name).to_owned(),
                colour: (*colour).to_owned(),
            })
            .collect(),
    }
}

/// A folder holding one store, whose builds are started anew for each call as they are in life.
struct Folder(TempDir);

impl Folder {
    fn new() -> Self {
        // Any test here can be the first to reach a log site.
        test_logs::init();
        Self(tempfile::tempdir().unwrap())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    fn store<F: JsonFormat>(&self) -> VersionedJsonFile<F> {
        VersionedJsonFile::new(self.path("names.json"))
    }

    fn load<F: JsonFormat>(&self) -> Option<F::Body> {
        self.store::<F>().load().unwrap()
    }

    fn save<F: JsonFormat>(&self, body: &F::Body) {
        self.store::<F>().save(body).unwrap();
    }

    fn write(&self, name: &str, content: &str) {
        fs::write(self.path(name), content).unwrap();
    }

    fn text(&self, name: &str) -> String {
        fs::read_to_string(self.path(name)).unwrap()
    }

    fn json(&self, name: &str) -> Value {
        serde_json::from_str(&self.text(name)).unwrap()
    }

    fn names(&self) -> Vec<String> {
        listing(self.0.path())
    }
}

/// A file of version 2 holding one item.
fn two(name: &str, generation: u64) -> String {
    json!({"version": 2, "generation": generation, "items": [{"name": name}]}).to_string()
}

/// A file of version 3 holding one red item.
fn three(name: &str, generation: u64) -> String {
    let items = json!([{"name": name, "colour": "red"}]);
    json!({"version": 3, "generation": generation, "items": items}).to_string()
}

fn warnings(log: &str) -> usize {
    log.matches("WARN").count()
}

#[test]
fn an_older_build_saves_beside_a_newer_file_and_reads_it_back() {
    let dir = Folder::new();
    dir.save::<Three>(&coloured(&[("a", "red")]));
    let newer = dir.text("names.json");

    let (loaded, log) = test_logs::capture(|| dir.load::<Two>());
    assert_eq!(loaded, None);
    assert_eq!(warnings(&log), 1, "{log}");
    for part in ["names.json", "version=3", "names.v2.json"] {
        assert!(log.contains(part), "{part} is not in: {log}");
    }

    let ((), log) = test_logs::capture(|| {
        dir.save::<Two>(&body(&["b"]));
        dir.save::<Two>(&body(&["b", "c"]));
    });
    assert_eq!(log, "", "saves come every second, so they log nothing");
    let (loaded, log) = test_logs::capture(|| dir.load::<Two>());
    assert_eq!(loaded, Some(body(&["b", "c"])));
    assert_eq!(warnings(&log), 1, "{log}");
    assert_eq!(dir.text("names.json"), newer);
    assert_eq!(dir.names(), ["names.json", "names.v2.json"]);
    let mode = fs::metadata(dir.path("names.v2.json")).unwrap();
    assert_eq!(mode.permissions().mode() & 0o777, 0o600, "private");
}

#[test]
fn after_an_upgrade_back_the_later_file_wins_and_the_newer_one_is_set_aside() {
    let dir = Folder::new();
    dir.save::<Three>(&coloured(&[("a", "red")]));
    let old = dir.text("names.json");
    dir.save::<Two>(&body(&["b"]));

    assert_eq!(dir.load::<Three>(), Some(coloured(&[("b", "none")])));
    assert_eq!(
        dir.names(),
        ["names.json", "names.v2.json"],
        "load moves nothing"
    );
    let ((), log) = test_logs::capture(|| dir.save::<Three>(&coloured(&[("b", "blue")])));
    assert_eq!(dir.json("names.json")["version"], 3);
    assert_eq!(dir.text("names.superseded.json"), old);
    assert_eq!(dir.names(), ["names.json", "names.superseded.json"]);
    assert_eq!(log.matches("INFO").count(), 1, "{log}");

    let ((), log) = test_logs::capture(|| dir.save::<Three>(&coloured(&[("c", "green")])));
    assert_eq!(log, "");
    assert_eq!(dir.text("names.superseded.json"), old);
    assert_eq!(dir.load::<Three>(), Some(coloured(&[("c", "green")])));

    assert_eq!(dir.load::<Two>(), None);
}

#[test]
fn the_later_file_wins_whatever_the_clock_says() {
    let day = Duration::from_hours(24);
    let touch = |path: PathBuf, time: SystemTime| {
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    };
    let now = SystemTime::now();

    // The older build saved last.
    let dir = Folder::new();
    dir.save::<Three>(&coloured(&[("first", "red")]));
    dir.save::<Two>(&body(&["second"]));
    touch(dir.path("names.json"), now + day);
    touch(dir.path("names.v2.json"), now - day);
    assert_eq!(dir.load::<Three>(), Some(coloured(&[("second", "none")])));

    // The newer build saved last; the stale file beside it was not removed.
    let dir = Folder::new();
    dir.save::<Three>(&coloured(&[("zeroth", "red")]));
    dir.save::<Two>(&body(&["first"]));
    let stale = dir.text("names.v2.json");
    dir.save::<Three>(&coloured(&[("second", "red")]));
    dir.write("names.v2.json", &stale);
    touch(dir.path("names.v2.json"), now + day);
    touch(dir.path("names.json"), now - day);
    assert_eq!(dir.load::<Three>(), Some(coloured(&[("second", "red")])));
}

/// What a crash left: its name, the files, and the colour of the content to load.
type State<'a> = (&'a str, &'a [(&'a str, &'a str)], &'a str);

#[test]
fn every_state_a_crash_can_leave_loads_the_later_content() {
    let (old, late, later) = (three("old", 4), two("late", 5), three("late", 6));
    let first = r#"{"version": 1, "generation": 2, "names": ["first"]}"#;
    let states: [State; 4] = [
        (
            "set aside, not yet rewritten",
            &[("names.superseded.json", &old), ("names.v2.json", &late)],
            "none",
        ),
        (
            "rewritten, the old file still beside it",
            &[
                ("names.json", &later),
                ("names.superseded.json", &old),
                ("names.v2.json", &late),
            ],
            "red",
        ),
        (
            "rewritten, two old files beside it",
            &[
                ("names.json", &later),
                ("names.superseded.json", &old),
                ("names.v1.json", first),
                ("names.v2.json", &late),
            ],
            "red",
        ),
        (
            "rewritten, one of the two removed",
            &[
                ("names.json", &later),
                ("names.superseded.json", &old),
                ("names.v1.json", first),
            ],
            "red",
        ),
    ];
    for (state, files, colour) in states {
        let dir = Folder::new();
        for (name, content) in files {
            dir.write(name, content);
        }
        assert_eq!(
            dir.load::<Three>(),
            Some(coloured(&[("late", colour)])),
            "{state}"
        );
        dir.save::<Three>(&coloured(&[("next", "blue")]));
        assert_eq!(
            dir.names(),
            ["names.json", "names.superseded.json"],
            "{state}"
        );
        assert_eq!(dir.text("names.superseded.json"), old, "{state}");
        assert_eq!(
            dir.load::<Three>(),
            Some(coloured(&[("next", "blue")])),
            "{state}"
        );
    }
}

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
fn three_builds_share_a_folder() {
    let dir = Folder::new();
    dir.save::<Four>(&coloured(&[("four", "red")]));
    let newest = dir.text("names.json");
    dir.save::<Three>(&coloured(&[("three", "green")]));
    dir.save::<Two>(&body(&["two"]));
    assert_eq!(dir.text("names.json"), newest);
    assert_eq!(
        dir.names(),
        ["names.json", "names.v2.json", "names.v3.json"]
    );
    assert_eq!(dir.load::<Four>(), Some(coloured(&[("two", "none")])));

    // Version 3 runs last: it goes on from version 2's content, in its own file.
    let third = dir.text("names.v3.json");
    assert_eq!(dir.load::<Three>(), Some(coloured(&[("two", "none")])));
    dir.save::<Three>(&coloured(&[("three again", "green")]));
    assert_eq!(dir.text("names.json"), newest);
    assert_eq!(dir.text("names.superseded.json"), third);
    assert_eq!(
        dir.names(),
        ["names.json", "names.superseded.json", "names.v3.json"]
    );
    assert_eq!(
        dir.load::<Four>(),
        Some(coloured(&[("three again", "green")]))
    );
}

#[test]
fn a_file_of_a_newer_build_beside_it_is_counted_and_left_alone() {
    let dir = Folder::new();
    dir.write("names.json", &two("main", 1));
    let newer = three("newer", 8);
    dir.write("names.v3.json", &newer);
    assert_eq!(dir.load::<Two>(), Some(body(&["main"])));
    dir.save::<Two>(&body(&["next"]));
    assert_eq!(dir.text("names.v3.json"), newer);
    assert_eq!(dir.json("names.json")["generation"], 9);
    assert_eq!(dir.load::<Three>(), Some(coloured(&[("next", "none")])));
}

#[test]
fn a_name_that_is_not_ours_is_never_read_or_removed() {
    let dir = Folder::new();
    dir.write("names.json", &two("main", 1));
    let others = [
        "names.v.json",
        "names.v0.json",
        "names.v03.json",
        "names.v+2.json",
        "names.v2.json.corrupt-1",
        "names.vx.json",
        "other.v2.json",
    ];
    let content = two("not ours", 9);
    for name in others {
        dir.write(name, &content);
    }
    fs::create_dir(dir.path("names.v1.json")).unwrap();
    let before = dir.names();

    let (loaded, log) = test_logs::capture(|| {
        let loaded = dir.load::<Three>();
        dir.save::<Three>(&coloured(&[("next", "blue")]));
        loaded
    });
    assert_eq!(loaded, Some(coloured(&[("main", "none")])));
    assert_eq!(log, "");
    assert_eq!(dir.json("names.json")["generation"], 2);
    assert_eq!(dir.names(), before);
    for name in others {
        assert_eq!(dir.text(name), content, "{name}");
    }
}

#[test]
fn a_file_with_no_usable_generation_counts_as_zero() {
    for generation in [
        "",
        r#""generation": null,"#,
        r#""generation": "7","#,
        r#""generation": -7,"#,
        r#""generation": 7.5,"#,
    ] {
        let dir = Folder::new();
        let content = format!(r#"{{"version": 2, {generation} "items": [{{"name": "a"}}]}}"#);
        dir.write("names.json", &content);
        assert_eq!(dir.load::<Two>(), Some(body(&["a"])), "{content}");
        dir.save::<Two>(&body(&["b"]));
        assert_eq!(
            dir.json("names.json"),
            json!({"version": 2, "generation": 1, "items": [{"name": "b"}]}),
            "{content}"
        );
    }
}

#[test]
fn the_highest_generation_stays_the_highest() {
    let dir = Folder::new();
    dir.write("names.json", &two("a", u64::MAX));
    dir.save::<Two>(&body(&["b"]));
    assert_eq!(dir.json("names.json")["generation"], u64::MAX);
}

#[test]
fn equal_generations_prefer_the_main_file_then_the_higher_number() {
    let dir = Folder::new();
    dir.write(
        "names.v1.json",
        r#"{"version":1,"generation":5,"names":["one"]}"#,
    );
    dir.write("names.v2.json", &two("two", 5));
    assert_eq!(dir.load::<Three>(), Some(coloured(&[("two", "none")])));
    dir.write("names.json", &three("main", 5));
    assert_eq!(dir.load::<Three>(), Some(coloured(&[("main", "red")])));
}

#[test]
fn a_format_that_does_not_save_beside_writes_no_generation_and_refuses() {
    let dir = Folder::new();
    dir.write("names.json", &two("a", 7));
    dir.write("names.v2.json", &two("not read", 9));
    assert_eq!(dir.load::<Names>(), Some(body(&["a"])));
    dir.save::<Names>(&body(&["b"]));
    assert_eq!(
        dir.json("names.json"),
        json!({"version": 2, "items": [{"name": "b"}]})
    );

    let newer = three("newer", 1);
    dir.write("names.json", &newer);
    let store = dir.store::<Names>();
    assert!(matches!(store.load(), Err(StoreError::Newer { .. })));
    let refused = store.save(&body(&["c"]));
    assert!(matches!(refused, Err(StoreError::Newer { .. })));
    assert_eq!(dir.text("names.json"), newer);
    assert_eq!(dir.names(), ["names.json", "names.v2.json"]);
}

#[test]
fn a_newer_layout_in_this_builds_own_file_is_never_written_over() {
    let dir = Folder::new();
    dir.write("names.json", &three("newer", 1));
    let copied = three("copied", 2);
    dir.write("names.v2.json", &copied);
    assert_eq!(dir.load::<Two>(), None);
    let refused = dir.store::<Two>().save(&body(&["b"]));
    assert!(
        matches!(&refused, Err(StoreError::Newer { path, found: 3, .. }) if path.ends_with("names.v2.json")),
        "{refused:?}"
    );
    assert_eq!(dir.text("names.v2.json"), copied);

    // The same beside a main file this build reads: neither read nor removed.
    dir.write("names.json", &two("main", 1));
    assert_eq!(dir.load::<Two>(), Some(body(&["main"])));
    dir.save::<Two>(&body(&["next"]));
    assert_eq!(dir.text("names.v2.json"), copied);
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

#[test]
fn a_failed_set_aside_fails_the_save_and_changes_nothing() {
    let dir = Folder::new();
    let (main, beside) = (three("main", 1), two("beside", 2));
    dir.write("names.json", &main);
    dir.write("names.v2.json", &beside);
    // A file cannot be renamed over a folder.
    fs::create_dir(dir.path("names.superseded.json")).unwrap();
    let failed = dir.store::<Three>().save(&coloured(&[("next", "blue")]));
    assert!(
        matches!(
            failed,
            Err(StoreError::Io {
                action: "set aside",
                ..
            })
        ),
        "{failed:?}"
    );
    assert_eq!(dir.text("names.json"), main);
    assert_eq!(dir.text("names.v2.json"), beside);
}

#[test]
fn load_removes_the_stale_temp_files_of_every_name() {
    let dir = Folder::new();
    for name in ["names.json", "names.v1.json", "names.v2.json"] {
        let temp = dir.path(&format!(".{name}.1.1.jetty-tmp"));
        File::create(temp)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();
    }
    assert_eq!(dir.load::<Two>(), None);
    assert_eq!(dir.names(), Vec::<String>::new());
}
