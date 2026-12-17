use std::fs;
use std::os::unix::fs::FileExt;
use std::path::Path;
use std::time::Instant;

use witty_agents::{AgentCmd, CLAUDE_CODE_ID};
use witty_core::AgentEvent;
use witty_core::{AdapterId, ConsentChoiceCore};

use crate::scripted::*;
use crate::support::*;

/// The shape of every "changed between read and rename" case: the other writer's change runs
/// inside `apply_integration`; the Add is refused with the one Notice, the other writer's result
/// is left as `after` says, nothing is backed up, and the next detection asks again and writes.
pub(crate) fn assert_refused_then_asked_again(
    dir: &tempfile::TempDir,
    scripted: Scripted,
    visible: &Path,
    after: impl Fn(),
) {
    let id = AdapterId::new("s1").unwrap();
    let mut h = scripted_host(vec![scripted]);
    h.ask_consent(1);
    h.send(add(id.clone()));
    let AgentEvent::Notice(text) = h.expect("a Notice", is_notice) else {
        unreachable!()
    };
    assert!(text.contains("Could not add"), "{text}");
    // The change check refused it, not a panic in the racing action (which also says "Could not add").
    assert!(
        text.contains("changed while Witty prepared the change"),
        "{text}"
    );
    after();
    let seen = h.barrier();
    assert!(seen.iter().all(|e| !is_notice(e)), "one Notice: {seen:?}");
    let names: Vec<String> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names
            .iter()
            .all(|n| !n.contains("witty-backup") && !n.contains("tmp")),
        "no backup or temp file: {names:?}"
    );

    h.claude_in(2);
    h.expect("ConsentNeeded again", is_consent_needed);
    h.send(add(id));
    h.barrier();
    assert_eq!(
        fs::read(visible).unwrap(),
        b"scripted",
        "the second Add wrote"
    );
}

#[test]
fn a_file_changed_since_it_was_read_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, b"{\"theme\":\"dark\"}").unwrap();
    let theirs: &[u8] = b"{\"theme\":\"light\",\"other\":true}";
    let p = path.clone();
    let scripted = Scripted::new("s1")
        .offering(&path)
        .racing(move || fs::write(&p, theirs).unwrap());
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(
            fs::read(&path).unwrap(),
            theirs,
            "the other writer's bytes survive"
        );
    });
}

/// An in-place rewrite of the same length that sets the modification time back leaves the file's
/// identity, size and modification time as they were; only the change time (which a user cannot
/// set) tells it apart.
#[test]
fn a_rewrite_that_kept_the_inode_size_and_mtime_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, b"{\"theme\":\"dark\"}").unwrap();
    let theirs: &[u8] = b"{\"theme\":\"mono\"}";
    let p = path.clone();
    let scripted = Scripted::new("s1").offering(&path).racing(move || {
        let meta = fs::metadata(&p).unwrap();
        let (modified, before) = (
            meta.modified().unwrap(),
            witty_platform::file_change_time(&meta),
        );
        let f = fs::OpenOptions::new().write(true).open(&p).unwrap();
        // Rewrite until the change time moves: on a tick-granular clock the first write can land
        // in the tick the stamp was taken in (spins, no sleep).
        let start = Instant::now();
        loop {
            f.write_all_at(theirs, 0).unwrap();
            let now = witty_platform::file_change_time(&f.metadata().unwrap());
            assert!(start.elapsed() < WAIT, "the change time never moved");
            if now != before {
                break;
            }
        }
        f.set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
    });
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(
            fs::read(&path).unwrap(),
            theirs,
            "the other writer's bytes survive"
        );
    });
}

#[test]
fn a_file_created_since_it_was_found_missing_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let p = path.clone();
    let scripted = Scripted::new("s1")
        .offering(&path)
        .racing(move || fs::write(&p, b"{}").unwrap());
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(fs::read(&path).unwrap(), b"{}");
    });
}

#[test]
fn a_file_deleted_since_it_was_read_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, b"{}").unwrap();
    let p = path.clone();
    let scripted = Scripted::new("s1")
        .offering(&path)
        .racing(move || fs::remove_file(&p).unwrap());
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert!(!path.exists(), "nothing was written over the deletion");
    });
}

#[test]
fn a_file_replaced_by_another_since_it_was_read_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, b"{}").unwrap();
    // The same size and bytes, a new file: only its identity differs.
    let (p, side) = (path.clone(), dir.path().join("side"));
    let scripted = Scripted::new("s1").offering(&path).racing(move || {
        fs::write(&side, b"{}").unwrap();
        fs::rename(&side, &p).unwrap();
    });
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(fs::read(&path).unwrap(), b"{}");
    });
}

#[test]
fn a_symlink_swapped_in_since_it_was_read_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let elsewhere = dir.path().join("elsewhere.json");
    fs::write(&path, b"{}").unwrap();
    fs::write(&elsewhere, b"{}").unwrap();
    let (p, e) = (path.clone(), elsewhere.clone());
    let scripted = Scripted::new("s1").offering(&path).racing(move || {
        fs::remove_file(&p).unwrap();
        std::os::unix::fs::symlink(&e, &p).unwrap();
    });
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(
            fs::read(&elsewhere).unwrap(),
            b"{}",
            "the link's target is untouched"
        );
    });
}

#[test]
fn a_symlinked_settings_file_changed_since_it_was_read_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target.json");
    let path = dir.path().join("settings.json");
    fs::write(&target, b"{\"a\":1}").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let theirs: &[u8] = b"{\"a\":1,\"b\":2}";
    let t = target.clone();
    let scripted = Scripted::new("s1")
        .offering(&path)
        .racing(move || fs::write(&t, theirs).unwrap());
    assert_refused_then_asked_again(&dir, scripted, &path, || {
        assert_eq!(fs::read(&target).unwrap(), theirs);
        assert!(
            fs::symlink_metadata(&path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    });
}

#[test]
fn only_the_newest_backups_are_kept() {
    let fx = fixture();
    fs::write(fx.settings(), b"{\"theme\":\"dark\"}").unwrap();
    for n in 1..=5 {
        fs::write(
            fx.config.join(format!("settings.json.witty-backup-{n}")),
            format!("old {n}"),
        )
        .unwrap();
    }
    // Never deleted: a look-alike name, a folder with a backup's name, another file's backup.
    let lookalike = fx.config.join("settings.json.witty-backup-12x");
    let folder = fx.config.join("settings.json.witty-backup-99999");
    let other = fx.config.join("other.json.witty-backup-1");
    fs::write(&lookalike, b"keep").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(&other, b"keep").unwrap();

    let mut h = fx.start(&MemStore::default(), None, procs("claude"));
    h.ask_consent(1);
    h.send(AgentCmd::Consent {
        adapter: AdapterId::new(CLAUDE_CODE_ID).unwrap(),
        choice: ConsentChoiceCore::Add,
    });
    let seen = h.barrier();
    assert!(seen.is_empty(), "{seen:?}");

    let files: Vec<String> = backups(&fx.config, "settings.json")
        .iter()
        .filter(|p| p.is_file())
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files.len(), 3, "{files:?}");
    assert!(
        files.contains(&"settings.json.witty-backup-5".to_owned()),
        "{files:?}"
    );
    assert!(
        files.contains(&"settings.json.witty-backup-4".to_owned()),
        "{files:?}"
    );
    assert!(
        files
            .iter()
            .any(|n| n != "settings.json.witty-backup-5" && n != "settings.json.witty-backup-4"),
        "this write's own backup is the newest: {files:?}"
    );
    assert!(lookalike.is_file() && other.is_file() && folder.is_dir());
}
