use std::path::Path;
use std::sync::{Arc, Mutex};

use super::*;

/// A helper process for the file tests: pid `pid`, started at tick `pid * 10`.
fn helper(pid: u32) -> ProcessKey {
    ProcessKey {
        pid,
        started: u64::from(pid) * 10,
    }
}

/// The processes alive, shared with the stores' liveness checks.
#[derive(Clone, Default)]
struct Alive(Arc<Mutex<Vec<ProcessKey>>>);

impl Alive {
    fn of(pids: &[u32]) -> Self {
        let a = Self::default();
        *a.0.lock().unwrap() = pids.iter().map(|&p| helper(p)).collect();
        a
    }

    fn end(&self, pid: u32) {
        self.0.lock().unwrap().retain(|k| *k != helper(pid));
    }

    /// The store of helper `pid` in `dir`, which sees these processes alive.
    fn store(&self, dir: &Path, pid: u32) -> FileShown {
        let alive = self.clone();
        FileShown::new(dir, helper(pid), move |k| {
            alive.0.lock().unwrap().contains(&k)
        })
    }
}

/// The names in `dir`, sorted; none when it is missing.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn file_shown_keeps_one_file_per_helper() {
    let tmp = tempfile::tempdir().unwrap();
    // The folder may not exist yet.
    let dir = tmp.path().join("witty").join("tray-shown");
    let alive = Alive::of(&[1]);
    let store = alive.store(&dir, 1);
    assert_eq!(store.load(), [], "a missing folder is an empty record");
    let shown = vec![entry(3, ":1.5"), entry(u32::MAX, ":1.12"), entry(0, ":1.5")];
    store.save(&shown).unwrap();
    assert_eq!(names(&dir), ["1-10"], "no temporary file is left behind");
    assert_eq!(
        std::fs::read_to_string(dir.join("1-10")).unwrap(),
        ":1.5 3\n:1.12 4294967295\n:1.5 0\n"
    );
    assert_eq!(store.load(), [], "its own record is not left over");
    store.save(&[]).unwrap();
    assert_eq!(
        names(&dir),
        Vec::<String>::new(),
        "an empty record is no file"
    );
    // A server the format cannot hold is not written.
    store
        .save(&[
            entry(1, ""),
            entry(2, "a b"),
            entry(3, "a\nb"),
            entry(4, ":1.5"),
        ])
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("1-10")).unwrap(),
        ":1.5 4\n"
    );
    // What is written is always short enough to be read back: the newest entries are kept.
    let long = "x".repeat(255);
    let many: Vec<_> = (0..128).map(|i| entry(i, &long)).collect();
    store.save(&many).unwrap();
    assert!(std::fs::metadata(dir.join("1-10")).unwrap().len() <= 16 * 1024);
    alive.end(1);
    let back = alive.store(&dir, 2).load();
    assert!(!back.is_empty() && back.len() < 128, "{}", back.len());
    assert_eq!(back.last(), many.last());
}

#[test]
fn helpers_overlapping_at_a_handover_keep_each_others_entries() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let alive = Alive::of(&[1, 2]);
    // The old helper (1) is still closing its notifications while the new one (2) starts and shows.
    let old = alive.store(dir, 1);
    old.save(&[entry(1, ":1.1"), entry(2, ":1.1")]).unwrap();
    let new = alive.store(dir, 2);
    assert_eq!(new.load(), [], "a live helper's record is left to it");
    new.save(&[entry(1, ":1.2")]).unwrap();
    old.save(&[entry(2, ":1.1")]).unwrap();
    old.save(&[]).unwrap();
    alive.end(1);
    // The new helper crashes: the next one closes what it showed, and only that.
    alive.end(2);
    assert_eq!(alive.store(dir, 3).load(), [entry(1, ":1.2")]);
}

#[test]
fn a_dead_helpers_stale_save_temp_is_swept_and_a_fresh_one_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let alive = Alive::of(&[1, 4]);
    let leftover = |name: &str, age_secs: u64| {
        let file = std::fs::File::create(dir.join(name)).unwrap();
        let when = std::time::SystemTime::now() - std::time::Duration::from_secs(age_secs);
        file.set_modified(when).unwrap();
    };
    // A crashed save's leftovers: a dead helper's, old and new, and a live one's, old.
    leftover(".2-20.7.0.witty-tmp", 3600);
    leftover(".3-30.7.1.witty-tmp", 5);
    leftover(".4-40.7.0.witty-tmp", 3600);
    alive.store(dir, 1).load();
    assert_eq!(
        names(dir),
        [".3-30.7.1.witty-tmp", ".4-40.7.0.witty-tmp"],
        "only the dead helper's stale temp goes"
    );
}

#[test]
fn a_dead_helpers_record_is_taken_over_before_it_is_deleted() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let alive = Alive::of(&[1, 2, 4]);
    alive
        .store(dir, 1)
        .save(&[entry(3, ":1.5"), entry(4, ":1.6")])
        .unwrap();
    alive.store(dir, 2).save(&[entry(5, ":1.5")]).unwrap();
    alive.store(dir, 4).save(&[entry(9, ":1.7")]).unwrap();
    // A dead helper's half-written file.
    std::fs::write(dir.join("2-20.tmp"), ":1.5 6\n").unwrap();
    alive.end(1);
    alive.end(2);
    let next = alive.store(dir, 3);
    assert_eq!(
        next.load(),
        [entry(3, ":1.5"), entry(4, ":1.6"), entry(5, ":1.5")],
        "oldest helper first, each in its order; the live helper's are not taken"
    );
    assert_eq!(
        names(dir),
        ["3-30", "4-40"],
        "the dead helpers' files are gone"
    );
    // Taken over: if this helper (3) dies before closing them, the one after it still has them.
    assert_eq!(
        alive.store(dir, 5).load(),
        [entry(3, ":1.5"), entry(4, ":1.6"), entry(5, ":1.5")]
    );
}

#[test]
fn dead_helpers_are_taken_over_oldest_first_by_start() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    // pid 7 started before pid 2 (pids wrap).
    let older = ProcessKey {
        pid: 7,
        started: 10,
    };
    let newer = ProcessKey {
        pid: 2,
        started: 50,
    };
    FileShown::new(dir, newer, |_| true)
        .save(&[entry(2, ":1.2")])
        .unwrap();
    FileShown::new(dir, older, |_| true)
        .save(&[entry(1, ":1.1")])
        .unwrap();
    assert_eq!(
        FileShown::new(dir, helper(9), |_| false).load(),
        [entry(1, ":1.1"), entry(2, ":1.2")]
    );
}

#[test]
fn a_dead_helpers_record_is_kept_when_it_cannot_be_taken_over() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let alive = Alive::of(&[]);
    alive.store(dir, 1).save(&[entry(3, ":1.5")]).unwrap();
    // The new helper's own record cannot be written.
    std::fs::create_dir(dir.join("2-20")).unwrap();
    assert_eq!(alive.store(dir, 2).load(), [entry(3, ":1.5")]);
    assert!(dir.join("1-10").is_file(), "left for the helper after");
}

#[test]
fn a_bad_record_file_is_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let alive = Alive::of(&[]);
    std::fs::write(
        dir.join("1-10"),
        ":1.5 3\ngarbage\n:1.5 -1\n:1.5 4294967296\n 7\n:1.5 x\n\n:1.6  8\n:1.7 9 \n:1.8 10\n",
    )
    .unwrap();
    assert_eq!(
        alive.store(dir, 9).load(),
        [entry(3, ":1.5"), entry(10, ":1.8")]
    );
    std::fs::write(dir.join("1-10"), ":1.5 3\n".repeat(3000)).unwrap();
    assert_eq!(
        alive.store(dir, 9).load(),
        [],
        "a file this long is not a record"
    );
    assert!(!dir.join("1-10").exists(), "and it is deleted");
    // Names that are not a helper's, and a folder with a helper's name, are not touched.
    for name in ["notes", "1-", "-10", "1-10-2", "x-10", "1-10.bak", "+1-10"] {
        std::fs::write(dir.join(name), ":1.5 3\n").unwrap();
    }
    std::fs::create_dir(dir.join("2-20")).unwrap();
    assert_eq!(alive.store(dir, 9).load(), []);
    assert_eq!(
        names(dir),
        [
            "+1-10", "-10", "1-", "1-10-2", "1-10.bak", "2-20", "9-90", "notes", "x-10"
        ]
    );
}
